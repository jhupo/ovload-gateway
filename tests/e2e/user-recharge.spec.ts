import { expect, test } from '../../web/node_modules/@playwright/test'
import type { payments } from '../../web/src/api/payments'
import { mockWorkspaceSession } from './workspace-fixture'

type PaymentOrder = Awaited<ReturnType<typeof payments.order>>

const config = {
  enabled: true, subscriptionEnabled: false,
  methods: ['alipay', 'wechat'],
  minAmount: '1',
  maxAmount: '500',
  dailyLimit: '500',
  rechargeMultiplier: '1',
  feeRate: '0',
  tiers: [{ amount: '50', percent: '3' }],
  userOffers: [],
}
const orderId = '019bc52d-2109-7534-9fdb-51be1fc8c6a4'
const orderNumber = 'ORD202612010000000001'

test.beforeEach(async ({ page }) => {
  const session = await mockWorkspaceSession(page, 'customer')
  await page.route('**/api/v1/billing/balance', (route) => route.fulfill({
    json: {
      tenant_id: session.tenant_id,
      currency: 'USD',
      scale: 10,
      settled_usd: '42',
      held_usd: '0',
      available_usd: '42',
    },
  }))
})

test('uses the selected provider in the quote and creates an order', async ({ page }) => {
  await page.route('**/api/v1/payments/config', (route) => route.fulfill({ json: config }))
  const commands: { action: string; amount?: string; method?: string; idempotencyKey?: string }[] = []
  let order: PaymentOrder | undefined
  await page.route('**/api/v1/payments', (route) => {
    const command = route.request().postDataJSON() as typeof commands[number]
    commands.push(command)
    const quote = {
      amountCny: command.amount ?? '50',
      feeCny: command.method === 'wechat' ? '1.00' : '0.00',
      totalCny: command.method === 'wechat' ? '51.00' : '50.00',
      creditUsd: '7.00',
      bonusUsd: '0.20', bonusPercent: '3',
    }
    if (command.action === 'quote') return route.fulfill({ json: quote })
    if (command.action === 'create') {
      order = {
        ...quote,
        id: orderId, displayId: 1, number: orderNumber, planName: null,
        method: 'wechat',
        status: 'pending',
        checkout: { mode: 'qrcode', url: 'weixin://wxpay/bizpayurl?pr=fixture' },
        createdAt: '2026-01-01T00:00:00Z',
        expiresAt: '2099-01-01T00:00:00Z',
        paidAt: null,
      }
    }
    if (command.action === 'cancel' && order) order = { ...order, status: 'cancelled' }
    return route.fulfill({ json: order })
  })
  await page.goto('/user/recharge')
  const confirm = page.getByRole('button', { name: 'Confirm payment' })
  await page.getByRole('textbox', { name: 'Custom amount · CNY' }).fill('50.123')
  await page.getByRole('radio', { name: 'WeChat Pay' }).focus()
  await expect(page.locator('[data-sonner-toast][data-type="error"]:not([data-removed="true"])').getByText('Up to 2 decimal places allowed.')).toBeVisible()
  await expect(confirm).toBeDisabled()
  await page.getByRole('radio', { name: 'WeChat Pay' }).click()
  await page.getByRole('button', { name: '¥50 · +3%' }).click()
  await expect(page.getByTestId('recharge-selected-method')).toHaveText('WeChat Pay')
  await expect(page.getByTestId('recharge-payment-total')).toContainText('51.00')
  await confirm.click()
  const dialog = page.getByRole('dialog', { name: 'Balance recharge' })
  await expect(dialog).toContainText(orderNumber)
  await page.route('**/api/v1/payments/config', (route) => route.fulfill({
    json: { ...config, enabled: false, methods: [] },
  }))
  await page.reload()
  await expect(dialog).toContainText(orderNumber)
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('recharge-order-summary')).toHaveCount(0)
  await page.getByRole('button', { name: 'View current order' }).click()
  await expect(dialog).toContainText(orderNumber)
  expect(commands.find((command) => command.action === 'create')).toMatchObject({
    method: 'wechat',
    amount: '50',
    idempotencyKey: expect.stringMatching(/^[a-f0-9-]{36}$/),
  })
})

test('recovers an order after its create response is lost and the page reloads', async ({ page }) => {
  await page.route('**/api/v1/payments/config', (route) => route.fulfill({ json: config }))
  const quote = { amountCny: '50', feeCny: '0.00', totalCny: '50.00', creditUsd: '7.00', bonusUsd: '0.20', bonusPercent: '3' }
  const order: PaymentOrder = {
    ...quote,
    id: orderId, displayId: 1, number: orderNumber, planName: null,
    method: 'alipay',
    status: 'pending',
    checkout: { mode: 'redirect', url: 'https://openapi.alipay.com/gateway.do?fixture=1' },
    createdAt: '2026-01-01T00:00:00Z',
    expiresAt: '2099-01-01T00:00:00Z',
    paidAt: null,
  }
  const attempts: unknown[] = []
  await page.route('**/api/v1/payments', async (route) => {
    const command = route.request().postDataJSON()
    if (command.action === 'quote') return route.fulfill({ json: quote })
    if (command.action === 'create') {
      attempts.push(command)
      if (attempts.length === 1) return route.abort()
    }
    await route.fulfill({ json: order })
  })
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/user/recharge')
  await page.getByRole('button', { name: '¥50 · +3%' }).click()
  const confirm = page.getByRole('button', { name: 'Confirm payment' })
  const resume = page.getByRole('button', { name: 'Resume this order' })
  await confirm.click()
  await expect(resume).toBeEnabled()
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.reload()
  await expect(confirm).toBeDisabled()
  await expect(page.getByRole('textbox', { name: 'Custom amount · CNY' })).toHaveValue('50')
  await resume.click()
  await expect(page.getByRole('dialog', { name: 'Balance recharge' })).toContainText(orderNumber)
  expect(attempts).toHaveLength(2)
  expect(attempts[1]).toEqual(attempts[0])
  expect(attempts[1]).toMatchObject({ mobile: true, amount: '50', method: 'alipay' })
  await page.reload()
  await expect(page.getByRole('dialog', { name: 'Balance recharge' })).toContainText(orderNumber)
  await expect(resume).toHaveCount(0)
  expect(attempts).toHaveLength(2)
})

test('displays only configured payment methods and hides closed recharge', async ({ page }) => {
  let open = true
  await page.route('**/api/v1/payments/config', (route) => route.fulfill({
    json: { ...config, enabled: open, methods: open ? ['alipay'] : [] },
  }))
  await page.route('**/api/v1/payments', route => route.fulfill({json:{amountCny:'50',feeCny:'0',totalCny:'50',creditUsd:'51.50',bonusPercent:'3',bonusUsd:'1.50'}}))
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/user/recharge')
  await expect(page.getByRole('radio', { name: 'Alipay' })).toBeChecked()
  await expect(page.getByRole('radio', { name: 'WeChat Pay' })).toHaveCount(0)
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
  open = false
  await page.reload()
  await expect(page.getByText('Recharge and subscriptions are currently closed')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Confirm payment' })).toHaveCount(0)
  await expect(page.getByTestId('recharge-order-summary')).toHaveCount(0)
  await expect(page.getByRole('textbox', { name: 'Custom amount · CNY' })).toHaveCount(0)
})

test('checks out a plan directly through WeChat when recharge is disabled and resumes after reload', async ({ page }) => {
  const planId = '019bc52d-2109-7534-9fdb-51be1fc8c6a5'
  await page.setViewportSize({width: 390, height: 844})
  await page.route('**/api/v1/payments/config', route => route.fulfill({json:{...config,enabled:false,subscriptionEnabled:true}}))
  await page.route('**/api/v1/commerce/plans?*', route => route.fulfill({json:{
    total:1, users:[], records:[], plans:[{
      id:planId, revision:7, name:'Pro', description:'Developer', notes:'', features:'Coding',
      originalPriceCents:3900, priceCents:2900, dailyCents:800, weeklyCents:4000, monthlyCents:12000,
      unlimited:{daily:false,weekly:false,monthly:false}, sort:1,currencyLabel:'USD',days:30,
      resetTime:'00:00',timezone:'UTC',published:true,
    }],
  }}))
  const requests: unknown[] = []
  const attempts: unknown[] = []
  page.on('request', request=>{
    if(request.url().includes('/billing/balance') || request.url().endsWith('/engagement')) requests.push(request.url())
  })
  await page.route('**/api/v1/payments',route=>{
    const command=route.request().postDataJSON()
    const totals={amountCny:'203.00',feeCny:'2.03',totalCny:'205.03'}
    if(command.action==='quotePlan') return route.fulfill({json:{...totals,subscriptionRate:'7',settingsRevision:12}})
    if(command.action==='createPlan') {
      attempts.push(command)
      if(attempts.length===1) return route.abort()
    }
    return route.fulfill({json:{...totals,id:orderId,displayId:1,number:orderNumber,planName:'Pro',creditUsd:'0',method:'wechat',
      status:command.action==='refresh'?'paid':'pending', checkout:{mode:'qrcode',url:'weixin://wxpay/bizpayurl?pr=fixture'},
      createdAt:'2026-01-01T00:00:00Z',expiresAt:'2099-01-01T00:00:00Z',paidAt:null}})
  })
  await page.goto('/user/recharge')
  await page.getByRole('button',{name:'Buy plan'}).click()
  await expect(page.getByRole('tab',{name:'Balance recharge'})).toHaveCount(0)
  const review = page.getByRole('alertdialog')
  await review.getByRole('radio',{name:'WeChat Pay'}).click()
  await expect(review).toContainText('205.03')
  await review.getByRole('button',{name:'Confirm payment'}).click()
  const resume=page.getByRole('button',{name:'Resume this order'})
  await expect(resume).toBeEnabled()
  await page.reload()
  await resume.click()
  const dialog=page.getByRole('dialog',{name:'Pro'})
  await expect(dialog).toContainText(orderNumber)
  await dialog.getByRole('button',{name:/Refresh/i}).click()
  await expect(dialog).toContainText('Paid')
  expect(attempts).toHaveLength(2)
  expect(attempts[1]).toEqual(attempts[0])
  expect(attempts[0]).toMatchObject({action:'createPlan',planId,revision:7,settingsRevision:12,method:'wechat',mobile:true})
  expect(attempts[0]).not.toHaveProperty('amount')
  expect(requests).toEqual([])
})

test('opens the selected pending order from billing history without creating another payment', async ({ page }) => {
  await page.route('**/api/v1/payments/config', (route) => route.fulfill({ json: { ...config, tiers: [] } }))
  await page.route('**/api/v1/commerce/orders?*', (route) => route.fulfill({
    json: { orders: [{
      id: orderId, displayId: 1, number: orderNumber, user: 'Fixture customer', email: 'customer@example.invalid',
      type: 'plan', plan: 'Pro', credited: 0, paid: 5000, fee: 0, currency: 'CNY', method: 'wechat',
      status: 'pending', created: '2026-12-01T00:00:00Z', settled: null,
    }], total: 1 },
  }))
  const requests: unknown[] = []
  await page.route('**/api/v1/payments', (route) => {
    requests.push(route.request().postDataJSON())
    return route.fulfill({ json: {
      id: orderId, displayId: 1, number: orderNumber, planName: 'Pro', creditUsd: '0', amountCny: '50', feeCny: '0', totalCny: '50',
      method: 'wechat', status: 'pending', createdAt: '2026-12-01T00:00:00Z',
      expiresAt: '2099-01-01T00:00:00Z', paidAt: null,
      checkout: { mode: 'qrcode', url: 'weixin://wxpay/bizpayurl?pr=fixture' },
    } })
  })
  await page.goto('/user/recharge')
  await page.getByRole('link', { name: 'My orders', exact: true }).click()
  await page.getByRole('button', { name: `Order details · ${orderNumber}`, exact: true }).click()
  await page.getByRole('button', { name: 'Pay now', exact: true }).click()
  await expect(page.getByRole('dialog', { name: 'Pro' })).toContainText(orderNumber)
  expect(requests.length).toBeGreaterThan(0)
  for (const request of requests) expect(request).toEqual({ action: 'get', id: orderId })
})


test('closing billing dialogs preserves the recharge amount and focus', async ({ page }) => {
  await page.route('**/api/v1/payments/config', route => route.fulfill({ json: config }))
  await page.route('**/api/v1/payments', route => route.fulfill({ json: {
    amountCny: '25', feeCny: '0', totalCny: '25', creditUsd: '3.5', bonusPercent: '0', bonusUsd: '0',
  } }))
  await page.route('**/api/v1/commerce/orders?*', route => route.fulfill({ json: { orders: [], total: 0 } }))
  await page.route('**/api/v1/commerce/records?*', route => route.fulfill({ json: { records: [], total: 0 } }))
  await page.goto('/user/recharge')
  const amount = page.getByRole('textbox', { name: 'Custom amount · CNY' })
  await amount.fill('25')
  for (const name of ['My orders', 'My subscriptions']) {
    const trigger = page.getByRole('link', { name, exact: true })
    await trigger.click()
    const dialog = page.getByRole('dialog', { name, exact: true })
    await expect(dialog).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(dialog).not.toBeAttached()
    await expect(trigger).toBeFocused()
    await expect(amount).toHaveValue('25')
  }
})

test('simulation previews both payment channels without submitting a real order', async ({ page }) => {
  const actions: string[] = []
  await page.route('**/api/v1/payments/config', route => route.fulfill({ json: { ...config, simulation: true } }))
  await page.route('**/api/v1/payments', route => {
    actions.push(route.request().postDataJSON().action)
    return route.fulfill({ json: {
      simulation: true, amountCny: '50', feeCny: '0', totalCny: '50.00',
      creditUsd: '51.50', bonusUsd: '1.50', bonusPercent: '3',
    } })
  })
  await page.goto('/user/recharge')
  for (const name of ['Alipay', 'WeChat Pay']) {
    await page.getByRole('radio', { name }).click()
    await page.getByRole('button', { name: 'Preview payment' }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog).toContainText(name)
    await expect(dialog).toContainText('50.00')
    await expect(dialog.locator('svg[width="192"]')).toBeVisible()
    await expect(dialog.getByRole('link')).toHaveCount(0)
    await page.keyboard.press('Escape')
  }
  expect(actions).toEqual(['quote', 'quote'])
})


test('mobile preview navigates to a cashier and returns without creating an order', async ({ page }, info) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const actions: string[] = []
  await page.route('**/api/v1/payments/config', route => route.fulfill({ json: { ...config, simulation: true } }))
  await page.route('**/api/v1/payments', route => {
    actions.push(route.request().postDataJSON().action)
    return route.fulfill({ json: {
      simulation: true, mobileRedirect: true, amountCny: '50', feeCny: '0', totalCny: '50.00',
      creditUsd: '51.50', bonusUsd: '1.50', bonusPercent: '3',
    } })
  })
  await page.goto('/user/recharge')
  for (const name of ['Alipay', 'WeChat Pay']) {
    await page.getByRole('radio', { name }).click()
    await page.getByRole('button', { name: 'Preview payment' }).click()
    await expect(page).toHaveURL(/#payment-preview$/)
    const cashier = page.getByRole('dialog')
    await expect(cashier).toContainText(name)
    await expect(cashier).toContainText('50.00')
    await expect(cashier.locator('svg[width="192"]')).toHaveCount(0)
    await expect(cashier).toHaveCSS('height', '844px')
    await page.screenshot({ path: info.outputPath(name + '.png'), animations: 'disabled' })
    if (name === 'Alipay') await page.goBack()
    else await cashier.getByRole('button', { name: 'Back to recharge and plans' }).click()
    await expect(page).toHaveURL(/\/user\/recharge$/)
    await expect(cashier).not.toBeAttached()
    await expect(page.getByRole('radio', { name })).toBeChecked()
  }
  expect(actions.every(action => action === 'quote')).toBe(true)
})

for (const method of ['wechat', 'alipay'] as const) {
  test(`mobile ${method} opens checkout once and restores the order on return`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    const url = method === 'wechat' ? 'https://wx.tenpay.com/fixture' : 'https://openapi.alipay.com/gateway.do?fixture=1'
    const quote = { mobileRedirect: true, amountCny: '50', feeCny: '0', totalCny: '50.00', creditUsd: '51.50', bonusUsd: '1.50', bonusPercent: '3' }
    let opens = 0
    let creates = 0
    await page.route(url, route => {
      opens++
      return route.fulfill({ contentType: 'text/html', body: '<p>Test checkout</p>' })
    })
    await page.route('**/api/v1/payments/config', route => route.fulfill({ json: { ...config, methods: [method] } }))
    await page.route('**/api/v1/payments', route => {
      const command = route.request().postDataJSON()
      if (command.action === 'quote') return route.fulfill({ json: quote })
      if (command.action === 'create') {
        creates++
        expect(command.mobile).toBe(true)
      }
      return route.fulfill({ json: {
        ...quote, id: orderId, displayId: 1, number: orderNumber, method, planName: null, status: 'pending', checkout: { mode: 'redirect', url },
        createdAt: '2026-01-01T00:00:00Z', expiresAt: '2099-01-01T00:00:00Z', paidAt: null,
      } })
    })
    await page.goto('/user/recharge')
    await page.getByRole('button', { name: 'Confirm payment' }).click()
    await expect(page).toHaveURL(url)
    await page.goBack()
    await expect(page.getByRole('dialog')).toContainText(orderNumber)
    await expect(page.getByRole('dialog').getByRole('link')).toHaveAttribute('href', url)
    expect(creates).toBe(1)
    expect(opens).toBe(1)
  })
}
