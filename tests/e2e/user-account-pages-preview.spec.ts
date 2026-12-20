import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import type { CommercePage, Order } from '../../web/src/api/contracts/commerce'
import type { ReferralSummary } from '../../web/src/api/contracts/engagement'
import { mockCustomerUsage, mockCustomerWallet } from './customer-usage-fixture'
import { defaultSite } from './settings-api-fixture'
import { mockWorkspaceSession } from './workspace-fixture'

type Redeemed = CommercePage<'redemptions'>['redemptions'][number]

const created = '2026-12-01T00:00:00Z'
const order: Order = {
  id: 'fixture-order', displayId: 1, number: 'ORD202612010000000001', user: 'Fixture customer',
  email: 'customer@example.invalid', type: 'plan', plan: 'Fixture Pro',
  subscriptionId: 'fixture-subscription', subscriptionDisplayId: 42,
  credited: 0, paid: 5000, fee: 0, currency: 'CNY', method: 'wechat',
  status: 'paid', created, settled: created,
}
const redemption: Redeemed = {
  id: 'fixture-redemption', code: 'OVLD-xxxx-XY29', type: 'subscription',
  value: 0, planName: 'Fixture Pro', at: created,
}

async function mockOrders(page: Page) {
  const queries: URLSearchParams[] = []
  await page.route('**/api/v1/commerce/orders?*', (route) => {
    const params = new URL(route.request().url()).searchParams
    queries.push(params)
    const status = params.get('status')
    const orders: Order[] = [
      order,
      { ...order, id: 'pending-order', displayId: 2, number: 'ORD202612010000000002', subscriptionId: undefined, subscriptionDisplayId: undefined, status: 'pending', settled: null },
    ]
    const matches = orders.filter((record) => status === 'all' || record.status === status)
    return route.fulfill({ json: { orders: matches, total: matches.length } })
  })
  return queries
}

test.beforeEach(async ({ page }) => {
  await mockWorkspaceSession(page, 'customer')
  await mockCustomerWallet(page)
  await page.emulateMedia({ reducedMotion: 'reduce' })
})

test('customer sign out returns to sign-in without rendering an authenticated error page', async ({ page }) => {
  let signedOut = false
  await page.route('**/api/v1/auth/session', route => {
    if (route.request().method() === 'DELETE') {
      signedOut = true
      return route.fulfill({ status: 204 })
    }
    if (signedOut) return route.fulfill({ status: 401 })
    return route.fallback()
  })
  await page.route('**/api/v1/session', route =>
    signedOut ? route.fulfill({ status: 401 }) : route.fallback()
  )
  await page.route('**/api/admin/v1/session', route =>
    route.fulfill({ status: 401 })
  )
  await page.route('**/api/v1/auth/registration-policy', route => route.fulfill({
    json: {
      revision: 1, registration_enabled: true, verification_required: false,
      recovery_enabled: false, mail_available: false, oauth_providers: [],
      oauth_available: [], consent: { kind: 'disabled' },
    },
  }))
  await page.route('**/api/v1/auth/security-policy', route => route.fulfill({
    json: { humanVerification: false, siteKey: '' },
  }))
  await page.goto('/user/api-keys')
  await page.getByRole('button', { name: 'My account', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Sign out' }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Sign out', exact: true }).click()
  await expect(page).toHaveURL(/\/sign-in$/)
  await expect(page.getByRole('heading', { name: 'Welcome back', level: 1 })).toBeVisible()
  await expect(page.getByText(/Something went wrong|Application error/i)).toHaveCount(0)
})

test('orders render server status filters and user-visible payment details', async ({ page }) => {
  const queries = await mockOrders(page)
  await page.route('**/api/v1/site-settings', (route) => route.fulfill({
    json: { ...defaultSite, timezone: 'America/Los_Angeles' },
  }))
  await page.goto('/user/orders')
  const table = page.getByRole('table', { name: 'My orders', exact: true })
  await expect(table.locator('tbody tr')).toHaveCount(2)
  await expect(table.getByRole('columnheader', { name: 'Created', exact: true })).toBeVisible()
  const trigger = table.getByRole('button', { name: `Order details · ${order.number}`, exact: true })
  await trigger.click()
  const details = page.getByRole('dialog', { name: 'Order details', exact: true })
  await expect(details).toContainText(order.number)
  await expect(details.getByText('#42', { exact: true })).toBeVisible()
  await expect(details).not.toContainText('fixture-subscription')
  await expect(details).toContainText('WeChat Pay')
  await expect(details).toContainText('Paid')
  await expect(details).not.toContainText('America/Los_Angeles')
  await expect(details.getByText(/11\/30\/2026.*16:00/)).toHaveCount(2)
  await page.keyboard.press('Escape')
  await expect(trigger).toBeFocused()
  await page.getByRole('button', { name: 'Status', exact: true }).click()
  await page.getByRole('option', { name: /Pending/ }).click()
  await page.keyboard.press('Escape')
  await expect(table.locator('tbody tr')).toHaveCount(1)
  await expect(table).toContainText('ORD202612010000000002')
  expect(queries.at(-1)?.get('status')).toBe('pending')
})

test('redemption submits an idempotent command and displays only masked history', async ({ page }) => {
  const writes: unknown[] = []
  const filters: string[] = []
  await page.route('**/api/v1/commerce/redemptions?*', (route) => {
    const type = new URL(route.request().url()).searchParams.get('type') ?? ''
    filters.push(type)
    const records = [
      { ...redemption, id: 'balance-redemption', code: 'BALN-xxxx-TD12', type: 'balance' as const, value: 1000 },
      ...(writes.length ? [redemption] : []),
    ].filter((record) => type === 'all' || type === record.type)
    return route.fulfill({ json: { redemptions: records, total: records.length } })
  })
  await page.route('**/api/v1/engagement', (route) => {
    expect(route.request().method()).toBe('POST')
    writes.push(route.request().postDataJSON())
    return route.fulfill({ json: {} })
  })
  await page.goto('/user/redeem')
  const input = page.getByRole('textbox', { name: 'Redemption code', exact: true })
  await input.fill('  CODE-FIXTURE-XY29  ')
  await input.press('Enter')
  await expect(input).toHaveValue('')
  expect(writes).toEqual([{
    op: 'commerce', key: expect.stringMatching(/^[a-f0-9-]{36}$/),
    command: { action: 'redeem', code: 'CODE-FIXTURE-XY29' },
  }])
  const history = page.getByRole('table', { name: 'Redemption history', exact: true })
  await expect(history).toContainText('OVLD…XY29')
  await expect(history).not.toContainText('CODE-FIXTURE-XY29')
  await page.getByRole('button', { name: 'Subscription plan', exact: true }).click()
  await page.keyboard.press('Escape')
  await expect(history.locator('tbody tr')).toHaveCount(1)
  await expect(history).toContainText('Fixture Pro')
  expect(filters.at(-1)).toBe('subscription')
  expect(await page.evaluate(() => JSON.stringify({ ...sessionStorage, ...localStorage }))).not.toContain('CODE-FIXTURE-XY29')
})

test('referrals combine invitation sharing, rewards and independent record cursors', async ({ page }) => {
  const referrals: ReferralSummary = {
    enabled: true, rate: '10', freezeHours: '24',
    code: 'FIXTURE-REFERRAL', available: '12.50', frozen: '6.75', total: '31.25', invited: 8,
  }
  const historyRequests: string[] = []
  const limits: string[] = []
  const newerId = '016fc4b4-545e-4bd1-a7b2-000000000002'
  const olderId = '016fc4b4-545e-4bd1-a7b2-000000000001'
  await page.route('**/api/v1/referrals/summary', (route) => route.fulfill({ json: referrals }))
  await page.route('**/api/v1/referrals/history/*', (route) => {
    const url = new URL(route.request().url())
    historyRequests.push(url.pathname)
    limits.push(url.searchParams.get('limit') ?? '')
    if (url.pathname.endsWith('/transfers')) {
      return route.fulfill({ json: { kind: 'transfers', items: [], nextCursor: null } })
    }
    if (url.pathname.endsWith('/invitations')) {
      return route.fulfill({ json: {
        kind: 'invitations', items: [{ id: newerId, registeredAt: created, invitee: 'New customer' }], nextCursor: null,
      } })
    }
    const next = url.searchParams.has('before')
    if (next) {
      expect(url.searchParams.get('before')).toBe(created)
      expect(url.searchParams.get('before_id')).toBe(newerId)
    }
    return route.fulfill({ json: {
      kind: 'rebates',
      items: [{
        id: next ? olderId : newerId, createdAt: created, invitee: next ? 'Earlier invitee' : 'Later invitee',
        purchaseCents: 700, rebateCents: 70, status: 'released',
      }],
      nextCursor: next ? null : { id: newerId, createdAt: created },
    } })
  })
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: {
      writeText: async (value: string) => { Reflect.set(window, 'copiedInvitation', value) },
    } })
  })
  await page.goto('/user/settings')
  await expect(page.getByTestId('profile-summary')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Copy invitation link' })).toHaveCount(0)
  expect(historyRequests).toEqual([])
  const settings = page.getByRole('navigation', { name: 'Settings', exact: true })
  await expect(settings.getByRole('link', { name: /Referral/ })).toHaveCount(0)
  await page.getByRole('link', { name: 'Referral Rewards', exact: true }).click()
  await expect(page).toHaveURL(/\/user\/referrals$/)
  await page.getByRole('button', { name: 'Copy invitation link', exact: true }).click()
  await expect.poll(() => page.evaluate(() => Reflect.get(window, 'copiedInvitation'))).toBe(
    new URL('/sign-up?ref=FIXTURE-REFERRAL', page.url()).href
  )
  await expect(page.getByTestId('referral-available')).toHaveText('$12.50')
  await expect(page.getByTestId('referral-frozenBalance')).toHaveText('$6.75')
  await expect(page.getByTestId('referral-total')).toHaveText('$31.25')
  await expect(page.getByTestId('referral-invited')).toHaveText('8')
  await expect(page.getByRole('button', { name: 'Transfer to balance', exact: true })).toBeEnabled()
  const history = page.getByRole('table', { name: 'Rebates', exact: true })
  await expect(history).toContainText('Later invitee')
  const size = page.getByRole('combobox', { name: 'Rows per page' })
  await expect(size).toHaveText('10')
  await expect(page.getByRole('button', { name: 'Last page' })).toBeDisabled()
  await page.getByRole('button', { name: 'Next page', exact: true }).click()
  await expect(history).toContainText('Earlier invitee')
  await expect(page.getByText('Page 2 of 2', { exact: true }).filter({ visible: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Next page', exact: true })).toBeDisabled()
  expect(historyRequests.every((path) => path.endsWith('/history/rebates'))).toBe(true)
  await page.getByRole('tab', { name: 'Invitations' }).click()
  await expect(page).toHaveURL(/tab=invitations/)
  await expect(page.getByRole('table', { name: 'Invitations' })).toContainText('New customer')
  await page.getByRole('tab', { name: 'Rebates' }).click()
  await expect(history).toContainText('Earlier invitee')
  await expect(page.getByRole('button', { name: 'Next page', exact: true })).toBeDisabled()
  await size.click()
  await page.getByRole('option', { name: '20', exact: true }).click()
  await expect(history).toContainText('Later invitee')
  expect(limits.at(-1)).toBe('20')
  await expect(page.getByRole('button', { name: 'Previous page' })).toBeDisabled()
  await page.setViewportSize({ width: 360, height: 740 })
  for (const tab of ['Invitations', 'Transfers', 'Rebates']) {
    await page.getByRole('tab', { name: tab }).click()
    await expect(size).toBeEnabled()
    await expect(size).toHaveText(tab === 'Rebates' ? '20' : '10')
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
  }
})

test('disabled referrals redirect and do not expose invitation controls', async ({ page }) => {
  await mockCustomerUsage(page)
  await page.route('**/api/v1/workspace/visibility', (route) => route.fulfill({
    json: { channelStatus: true, lottery: true, referral: false, recharge: true, securityAudit: true },
  }))
  const requests: string[] = []
  page.on('request', (request) => {
    if (request.url().includes('/api/v1/referrals/')) requests.push(request.url())
  })
  await page.goto('/user/referrals')
  await expect(page).toHaveURL(/\/user\/dashboard$/)
  await page.goto('/user/settings')
  await expect(page.getByTestId('profile-summary')).toContainText('Fixture customer')
  await expect(page.getByRole('link', { name: 'Referral Rewards' })).toHaveCount(0)
  expect(requests).toEqual([])
  await expect(page.getByRole('button', { name: 'Copy invitation link', exact: true })).toHaveCount(0)
})

test('paused rewards keep mobile history and allow a single full balance transfer', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 })
  const writes: unknown[] = []
  const id = '016fc4b4-545e-4bd1-a7b2-000000000012'
  await page.route('**/api/v1/workspace/visibility', (route) => route.fulfill({
    json: { channelStatus: false, lottery: false, referral: true, recharge: true, securityAudit: false },
  }))
  await page.route('**/api/v1/referrals/summary', (route) => route.fulfill({ json: {
    enabled: false, rate: '10', freezeHours: '24', code: 'INACTIVE',
    available: writes.length ? '0' : '12.5', frozen: '2.25', total: '14.75', invited: 1,
  } }))
  await page.route('**/api/v1/referrals/history/*', (route) => {
    const kind = new URL(route.request().url()).pathname.split('/').at(-1)
    return route.fulfill({ json: { kind, nextCursor: null,
      items: kind === 'transfers' && writes.length ? [{ id, amountCents: 1250, createdAt: created }] : [],
    } })
  })
  await page.route('**/api/v1/engagement', (route) => {
    writes.push(route.request().postDataJSON())
    return route.fulfill({ json: { id, amountUsd: '12.5' } })
  })
  await page.goto('/user/referrals?tab=transfers')
  await expect(page.getByRole('tab', { name: 'Transfers' })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByText(/New referral rewards are paused/)).toBeVisible()
  await expect(page.getByRole('button', { name: /Copy invitation/ })).toHaveCount(0)
  await expect(page.getByTestId('referral-frozenBalance')).toHaveText('$2.25')
  const transfer = page.getByRole('button', { name: 'Transfer to balance' })
  await transfer.click()
  const dialog = page.getByRole('alertdialog')
  await expect(dialog).toContainText('$12.50')
  await dialog.getByRole('button', { name: 'Continue' }).click()
  await expect(transfer).toBeDisabled()
  await expect(page.getByRole('list', { name: 'Transfers' })).toContainText(id)
  await expect(page.getByTestId('referral-available')).toHaveText('$0.00')
  expect(writes).toEqual([{ op: 'transfer_referral', key: expect.stringMatching(/^[a-f0-9-]{36}$/) }])
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('mobile order and redemption records are accessible from billing and settings', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 900 })
  await mockOrders(page)
  await page.route('**/api/v1/commerce/redemptions?*', (route) => route.fulfill({
    json: { redemptions: [redemption], total: 1 },
  }))
  await page.goto('/user/orders')
  const orderDetails = page.getByRole('button', { name: `Order details · ${order.number}`, exact: true })
  await orderDetails.click()
  await expect(page.getByRole('dialog', { name: 'Order details', exact: true })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(orderDetails).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(page.getByRole('navigation', { name: 'Settings', exact: true })).toHaveCount(0)
  await page.getByRole('button', { name: 'Open navigation' }).click()
  await page.getByRole('dialog').getByRole('link', { name: 'Profile', exact: true }).click()
  const settings = page.getByRole('navigation', { name: 'Settings', exact: true })
  const redeem = settings.getByRole('link', { name: 'Redeem', exact: true })
  await redeem.click()
  await expect(page).toHaveURL(/\/user\/redeem$/)
  await expect(redeem).toHaveAttribute('aria-current', 'page')
  await expect(page.getByText('OVLD…XY29', { exact: true }).filter({ visible: true })).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('profile and redeem share the entrance motion on each navigation', async ({ page }) => {
  await page.route('**/api/v1/commerce/redemptions?*', (route) => route.fulfill({
    json: { redemptions: [], total: 0 },
  }))
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await page.goto('/user/settings')
  const section = page.locator('main [data-card-effect="reveal"]').filter({ has: page.locator('h3') }).first()
  await expect(section).toHaveCSS('animation-name', 'card-enter')
  for (const width of [1366, 375]) {
    await page.setViewportSize({ width, height: 800 })
    for (const path of ['/user/redeem', '/user/settings']) {
      await page.locator(`main a[href="${path}"]:visible`).first().click()
      await expect(page).toHaveURL(new RegExp(`${path}/?$`))
      await expect(section.locator('h3').first()).toHaveText(path.endsWith('redeem') ? 'Redeem' : 'Profile')
      await expect(section).toHaveCSS('animation-name', 'card-enter')
    }
  }
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await expect(section).toHaveCSS('animation-name', 'none')
})
