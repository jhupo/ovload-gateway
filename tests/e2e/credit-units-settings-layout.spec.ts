import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockWorkspaceSession } from './workspace-fixture'

test('recharge keeps the CNY payment distinct from the USD balance and credit', async ({ page }) => {
  const session = await mockWorkspaceSession(page, 'customer')
  await page.route('**/api/v1/billing/balance', (route) => route.fulfill({ json: {
    tenant_id: session.tenant_id, currency: 'USD', scale: 10, settled_usd: '39.12', held_usd: '0', available_usd: '39.12',
  } }))
  await page.route('**/api/v1/payments/config', (route) => route.fulfill({ json: {
    enabled: true, subscriptionEnabled: false, methods: ['alipay'], minAmount: '1', maxAmount: '500', dailyLimit: '500',
    rechargeMultiplier: '1', feeRate: '0', tiers: [], userOffers: [],
  } }))
  await page.route('**/api/v1/payments', (route) => route.fulfill({ json: {
    amountCny: '10', feeCny: '0', totalCny: '10', creditUsd: '7', bonusUsd: '0', bonusPercent: '0',
  } }))
  await page.goto('/user/recharge')
  await page.getByRole('textbox', { name: 'Custom amount · CNY' }).fill('10')
  const summary = page.getByTestId('recharge-order-summary')
  await expect(page.getByTestId('recharge-balance')).toHaveText(/\$39\.12/)
  await expect(summary.getByTestId('recharge-payment-total')).toHaveText(/(?:CNY|CN¥|¥)\s*10\.00/)
  await expect(summary.getByTestId('recharge-credit')).toHaveText(/\$7\.00/)
  await expect(summary).toContainText('USD')
})

for (const [locale, width] of [['en', 1440], ['zh', 390]] as const) {
  test(`settings navigation stays aligned as action controls change in ${locale} at ${width}px`, async ({ page }) => {
    await mockWorkspaceSession(page, 'customer', [], locale)
    await page.setViewportSize({ width, height: 900 })
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await page.route('**/api/v1/commerce/redemptions?*', (route) => route.fulfill({
      json: { redemptions: [], total: 0 },
    }))
    await page.goto('/user/settings')
    const heading = page.locator('main > [data-slot=page-heading]')
    const navigation = page.getByRole('navigation', { name: locale === 'en' ? 'Settings' : '设置', exact: true })
    await expect(navigation).toBeVisible()
    await page.evaluate(() => document.fonts.ready)
    const original = await heading.boundingBox()
    const tabPosition = await navigation.boundingBox()
    if (!original || !tabPosition) throw new Error('Settings layout did not render')
    await expect(navigation.getByRole('link')).toHaveCount(2)
    await expect(page.locator('a[href="/user/orders"], a[href="/user/subscriptions"]')).toHaveCount(0)
    const tabs = locale === 'en' ? ['Redeem', 'Profile'] : ['兑换', '个人资料']
    for (const [index, name] of tabs.entries()) {
      const link = navigation.getByRole('link', { name, exact: true })
      await link.click()
      await expect(link).toHaveAttribute('aria-current', 'page')
      await expect(page).toHaveURL(new RegExp('/user/' + ['redeem', 'settings'][index] + '/?$'))
      await expect.poll(async () => (await heading.boundingBox())?.height).toBe(original.height)
      await expect.poll(async () => (await navigation.boundingBox())?.y).toBe(tabPosition.y)
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
    }
  })
}
