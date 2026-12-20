import { expect, test } from '../../web/node_modules/@playwright/test'
import type { Order, Subscription } from '../../web/src/api/contracts/commerce'
import { newPlan } from '../../web/src/features/subscriptions/data'
import { defaultSite } from './settings-api-fixture'
import { mockWorkspaceSession } from './workspace-fixture'

const order: Order = {
  id: 'fixture-order', displayId: 1, number: 'ORD202601010000000001', user: 'Fixture customer',
  email: 'customer@example.invalid', type: 'balance', plan: '',
  credited: 700, paid: 5000, fee: 0, currency: 'CNY', method: 'wechat',
  status: 'paid', created: '2026-01-01T00:00:00Z', settled: '2026-01-01T00:00:00Z',
}

const subscriptions = ['Starter', 'Pro'].map<Subscription>((name, index) => ({
  id: `fixture-subscription-${index}`, displayId: index + 1, userId: 'fixture-user',
  plan: { ...newPlan(), id: `fixture-plan-${index}`, name },
  start: '2026-01-01T00:00:00Z', end: `2026-0${index + 2}-01T00:00:00Z`,
  dailyUsed: 0, monthlyUsed: 0, revoked: true, notes: '',
}))

for (const [locale, title] of [['en', 'My orders'], ['zh', '我的订单']] as const) {
  test(`command search finds the translated order link in ${locale}`, async ({ page }) => {
    await mockWorkspaceSession(page, 'customer', [], locale)
    await page.route('**/api/v1/commerce/orders?*', (route) => route.fulfill({
      json: { orders: [], total: 0 },
    }))
    await page.goto('/user/dashboard')
    await expect(page.getByTestId('user-workspace-header')).toBeVisible()
    await page.keyboard.press('Control+k')
    const search = page.locator('[cmdk-input]')
    await search.fill(title)
    const result = page.getByRole('option').filter({ hasText: title })
    await expect(result).toHaveCount(1)
    await result.click()
    await expect(page).toHaveURL(/\/user\/orders\/?$/)
  })
}

test('subscription history requests both server sort directions and restores keyboard focus', async ({ page }) => {
  await mockWorkspaceSession(page, 'customer')
  await page.route('**/api/v1/site-settings', (route) => route.fulfill({
    json: { ...defaultSite, timezone: 'Asia/Shanghai' },
  }))
  const sorts: string[] = []
  await page.route('**/api/v1/commerce/records?*', (route) => {
    const params = new URL(route.request().url()).searchParams
    const history = params.get('status') === 'history'
    const desc = params.get('desc')
    if (desc !== null) sorts.push(`${params.get('sort')}:${desc}`)
    const records = history ? (desc === 'true' ? subscriptions.toReversed() : subscriptions) : []
    return route.fulfill({ json: { records, total: records.length } })
  })
  await page.goto('/user/subscriptions')
  await page.getByRole('tab', { name: 'Subscription history', exact: true }).click()
  const table = page.getByRole('table', { name: 'Subscription history', exact: true })
  await expect(table).not.toContainText('Asia/Shanghai')
  const sort = table.getByRole('button', { name: /^Expires/ })
  for (const [direction, first] of [['Asc', 'Starter'], ['Desc', 'Pro']]) {
    await sort.focus()
    await page.keyboard.press('Enter')
    await page.getByRole('menuitem', { name: direction, exact: true }).click()
    await expect(sort).toBeFocused()
    await expect(table.locator('tbody tr').first()).toContainText(first)
  }
  expect(sorts).toEqual(['expiresAt:false', 'expiresAt:true'])
})

for (const width of [1440, 390]) {
  test(`order details retain their contents during exit at ${width}px`, async ({ page }) => {
    await mockWorkspaceSession(page, 'customer')
    await page.route('**/api/v1/commerce/orders?*', (route) => route.fulfill({
      json: { orders: [order], total: 1 },
    }))
    await page.setViewportSize({ width, height: 900 })
    await page.emulateMedia({ reducedMotion: 'no-preference' })
    await page.goto('/user/orders')
    const trigger = page.getByRole('button', { name: `Order details · ${order.number}`, exact: true })
    await trigger.click()
    const dialog = page.getByRole('dialog', { name: 'Order details', exact: true })
    await expect(dialog.locator('dl')).toContainText(order.number)
    const exitState = await dialog.evaluateHandle((element) => {
      const contents: boolean[] = []
      const observer = new MutationObserver(() => {
        if (element.isConnected && element.getAttribute('data-state') === 'closed')
          contents.push(!!element.querySelector('dl'))
      })
      observer.observe(element, { attributes: true, childList: true, subtree: true })
      element.addEventListener('animationend', (event) => {
        if (event.target === element && element.getAttribute('data-state') === 'closed') {
          observer.disconnect()
        }
      })
      return contents
    })
    await page.keyboard.press('Escape')
    await expect(dialog).not.toBeAttached()
    const frames = await exitState.jsonValue()
    await exitState.dispose()
    expect(frames).toContain(true)
    expect(frames.every(Boolean)).toBe(true)
    await expect(trigger).toBeFocused()
  })
}

for (const width of [390, 1440]) {
  test(`billing dialogs keep their bounds while data arrives at ${width}px`, async ({ page }) => {
    await mockWorkspaceSession(page, 'customer')
    await page.setViewportSize({ width, height: 844 })
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await page.route('**/api/v1/payments/config', route => route.fulfill({ json: {
      enabled: false, subscriptionEnabled: false, methods: [], minAmount: '1', maxAmount: '500',
      dailyLimit: '500', rechargeMultiplier: '1', feeRate: '0', tiers: [], userOffers: [],
    } }))
    await page.goto('/user/recharge')
    for (const [path, title] of [['orders', 'My orders'], ['records', 'My subscriptions']]) {
      const orders = Array.from({ length: 10 }, (_, i) => ({
        ...order, id: `order-${i}`, displayId: i + 1, number: `ORD20260101000000${String(i + 1).padStart(4, '0')}`,
      }))
      const records = Array.from({ length: 10 }, (_, i) => ({
        ...subscriptions[0], id: `subscription-${i}`, displayId: i + 1, end: '2099-01-01T00:00:00Z', revoked: false,
      }))
      let release!: () => void
      const pending = new Promise<void>(resolve => { release = resolve })
      await page.route(`**/api/v1/commerce/${path}?*`, async route => {
        await pending
        const history = new URL(route.request().url()).searchParams.get('status') === 'history'
        const rows = path === 'orders' ? orders : history ? [] : records
        await route.fulfill({ json: { [path]: rows, total: rows.length } })
      })
      const trigger = page.getByRole('link', { name: title, exact: true })
      await trigger.click()
      const dialog = page.getByRole('dialog', { name: title, exact: true })
      const pagination = dialog.getByRole('combobox', { name: 'Rows per page' })
      await expect(dialog.locator('[data-slot=skeleton]').first()).toBeVisible()
      await expect(pagination).toBeInViewport()
      const bounds = await dialog.boundingBox()
      const footer = await pagination.boundingBox()
      release()
      const last = dialog.getByRole('button', { name: path === 'orders' ? /order-9$/ : /subscription-9$/ })
      await last.scrollIntoViewIfNeeded()
      await expect(last).toBeInViewport()
      expect(await dialog.boundingBox()).toEqual(bounds)
      expect(await pagination.boundingBox()).toEqual(footer)
      expect(await dialog.evaluate(element => element.scrollTop)).toBe(0)
      if (path === 'records') {
        await dialog.getByRole('tab', { name: 'Subscription history' }).click()
        await expect(dialog.getByText('No results found.')).toBeVisible()
        expect(await dialog.boundingBox()).toEqual(bounds)
        expect(await pagination.boundingBox()).toEqual(footer)
      }
      await page.keyboard.press('Escape')
      await expect(trigger).toBeFocused()
    }
  })
}
