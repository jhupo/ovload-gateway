import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockCustomerUsage } from './customer-usage-fixture'
import { mockWorkspaceSession } from './workspace-fixture'

test('the sidebar waits for uncached visibility and uses the cache on refresh', async ({ page }) => {
  await mockWorkspaceSession(page, 'customer')
  await page.setViewportSize({ width: 1440, height: 900 })
  let release = () => {}
  let response = new Promise<void>((resolve) => { release = resolve })
  let rechargeEnabled = true
  const endpoint = '**/api/v1/workspace/visibility'
  await page.route(endpoint, async (route) => {
    await response
    return route.fulfill({ json: {
      channelStatus: true, lottery: true, referral: true, recharge: rechargeEnabled, securityAudit: true,
    } })
  })
  const sidebar = page.locator('[data-slot=sidebar-inner]')
  const recharge = sidebar.locator('a[href="/user/recharge"]')
  const firstRequest = page.waitForRequest(endpoint)
  await page.goto('/user/developer')
  await firstRequest
  await expect(sidebar.locator('[data-slot=skeleton]').first()).toBeVisible()
  await expect(sidebar.getByRole('link')).toHaveCount(0)
  release()
  await expect(recharge).toBeVisible()

  response = new Promise<void>((resolve) => { release = resolve })
  rechargeEnabled = false
  const revalidation = page.waitForRequest(endpoint)
  await page.reload()
  await revalidation
  await expect(recharge).toBeVisible()
  release()
  await expect(recharge).toHaveCount(0)
})

for (const width of [1440, 768, 390, 320]) {
  test(`customer header persists and subscription tabs stay horizontal at ${width}px`, async ({ page }) => {
    await mockWorkspaceSession(page, 'customer')
    await mockCustomerUsage(page)
    await page.route('**/api/v1/commerce/records?*', (route) => route.fulfill({
      json: { records: [], total: 0 },
    }))
    await page.route('**/api/v1/api-keys?*', (route) => route.fulfill({
      json: { items: [], total: 0, page: 1 },
    }))
    await page.route('**/api/v1/api-key-groups', (route) => route.fulfill({ json: { items: [] } }))
    await page.setViewportSize({ width, height: 900 })
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'light' })
    await page.route('**/api/v1/payments/config', (route) => route.fulfill({ json: {
      enabled: false, subscriptionEnabled: false, methods: [], minAmount: '1', maxAmount: '500',
      dailyLimit: '500', rechargeMultiplier: '1', feeRate: '0', tiers: [], userOffers: [],
    } }))
    await page.route('**/api/v1/commerce/orders?*', (route) => route.fulfill({
      json: { orders: [], total: 0 },
    }))
    await page.goto('/user/recharge')
    await expect(page.getByText('Recharge and subscriptions are currently closed')).toBeVisible()
    await expect(page.locator('main#content')).toHaveAttribute('data-layout', 'fixed')
    const header = page.getByTestId('user-workspace-header')
    const originalHeader = await header.elementHandle()
    const billing = page.getByRole('navigation', { name: 'Recharge / Subscribe', exact: true })
    const subscriptions = billing.getByRole('link', { name: 'My subscriptions', exact: true })
    const orders = billing.getByRole('link', { name: 'My orders', exact: true })
    const initialPosition = await billing.boundingBox()
    await orders.click()
    const orderDialog = page.getByRole('dialog', { name: 'My orders', exact: true })
    await expect(orderDialog).toBeVisible()
    await expect(page).toHaveURL(/\/user\/orders$/)
    if (width >= 1024) {
      await expect(page.locator('[data-slot=sidebar-inner] a[href="/user/recharge"]')).toHaveAttribute('data-active', 'true')
    }
    await page.goBack()
    await expect(orderDialog).toHaveCount(0)
    await expect(orders).toBeFocused()
    await expect.poll(async () => (await billing.boundingBox())?.y).toBe(initialPosition?.y)
    await subscriptions.click()
    const dialog = page.getByRole('dialog', { name: 'My subscriptions', exact: true })
    await expect(dialog).toBeVisible()
    await expect(page).toHaveURL(/\/user\/subscriptions$/)
    const views = page.getByRole('tablist', { name: 'Subscription views', exact: true })
    await expect(views).toHaveAttribute('aria-orientation', 'horizontal')
    await expect(views).toHaveCSS('flex-direction', 'row')
    const current = await views.getByRole('tab', { name: 'Current subscriptions', exact: true }).boundingBox()
    const history = await views.getByRole('tab', { name: 'Subscription history', exact: true }).boundingBox()
    expect(Math.abs(current!.y - history!.y)).toBeLessThan(2)
    expect(history!.x).toBeGreaterThan(current!.x)
    const track = await views.boundingBox()
    expect(history!.y + history!.height).toBeLessThanOrEqual(track!.y + track!.height)
    await expect(page.getByRole('combobox', { name: 'Rows per page' })).toBeInViewport({ ratio: 1 })

    await dialog.getByRole('button', { name: 'Close', exact: true }).click()
    await expect(subscriptions).toBeFocused()
    await expect(page).toHaveURL(/\/user\/recharge$/)
    for (const name of ['API keys', 'Dashboard']) {
      if (width < 1024) await page.getByRole('button', { name: 'Open navigation' }).click()
      const navigation = width < 1024 ? page.getByRole('dialog') : page.locator('[data-slot=sidebar-inner]')
      await navigation.getByRole('link', { name, exact: true }).click()
      await expect(page.getByRole('heading', { name, exact: true })).toBeVisible()
      await expect(page.locator('header')).toHaveCount(1)
      expect(await originalHeader!.evaluate((element) => element.isConnected)).toBe(true)
      await expect(header.getByRole('button', { name: 'Toggle theme', exact: true })).toBeVisible()
      await expect(header.getByRole('button', { name: 'Language', exact: true })).toBeVisible()
      await expect(header.getByRole('button', { name: 'My account', exact: true })).toBeVisible()
    }
    await page.goto('/user/developer')
    const quickStart = page.locator('#quick-start')
    const protocols = quickStart.getByRole('tab')
    await expect(protocols).toHaveCount(4)
    for (const protocol of await protocols.all()) {
      await protocol.click()
      await expect(protocol).toHaveAttribute('aria-selected', 'true')
      const tabs = await quickStart.getByRole('tablist').boundingBox()
      const button = await protocol.boundingBox()
      const panel = await quickStart.getByRole('tabpanel').boundingBox()
      expect(button!.y + button!.height).toBeLessThanOrEqual(tabs!.y + tabs!.height)
      expect(panel!.y).toBeGreaterThanOrEqual(tabs!.y + tabs!.height)
    }
    await header.getByRole('button', { name: 'Toggle theme', exact: true }).click()
    await expect(page.locator('html')).toHaveClass(/(?:^|\s)dark(?:\s|$)/)
    await header.getByRole('button', { name: 'Language', exact: true }).click()
    await page.getByRole('menuitem', { name: '中文', exact: true }).click()
    await expect(header.getByRole('button', { name: '语言', exact: true })).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
  })
}
