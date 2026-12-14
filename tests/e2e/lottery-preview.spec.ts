import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockPageSettings, unavailable } from './settings-api-fixture'

test('winning records distinguish a failed load from an empty result and can retry', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await mockPageSettings(page)
  let failed = true
  await page.route('**/api/admin/v1/engagement/lottery', route => {
    if (failed) return unavailable(route)
    return route.fulfill({ json: {
      current: null,
      winners: [{
        id: 'winner-1', name: 'Test winner', username: 'Test winner', email: 'winner@example.invalid',
        round: 1, rewardCents: 500, drawnAt: '2026-01-01T00:00:00Z',
      }],
      personalWinnings: [],
      rounds: [],
    } })
  })
  await page.goto('/page-settings')
  await page.getByRole('tab', { name: 'Lottery', exact: true }).click()
  const winners = page.getByTestId('lottery-winners')
  const retry = page.locator('[data-sonner-toast][data-type=error]').getByRole('button', { name: 'Retry', exact: true })
  await expect(retry).toBeVisible()
  await expect(winners.getByText('No matching winning records')).toHaveCount(0)

  failed = false
  await retry.click()
  await expect(winners.getByText('Test winner', { exact: true })).toBeVisible()
  await expect(retry).toHaveCount(0)
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
})

test('saves lottery visibility independently of monitoring and active round commands', async ({ page }) => {
  const settings = await mockPageSettings(page)
  const commands: string[] = []
  await page.route('**/api/admin/v1/engagement/lottery', (route) => route.fulfill({
    json: { current: null, winners: [], personalWinnings: [], rounds: [] },
  }))
  await page.route('**/api/admin/v1/engagement', (route) => {
    commands.push(route.request().method())
    return route.fulfill({ json: {} })
  })
  await page.goto('/page-settings')
  const tab = page.getByRole('tab', { name: 'Lottery', exact: true })
  await tab.click()
  const visibility = page.getByRole('switch', { name: 'Lottery page', exact: true })
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  await expect(visibility).not.toBeChecked()
  const monitoring = settings.current().values.monitoring
  await visibility.check()
  await save.click()
  await expect(save).toBeDisabled()
  expect(settings.current().values).toMatchObject({ lotteryEnabled: true, monitoring })
  expect(commands).toEqual([])
  await page.reload()
  await tab.click()
  await expect(visibility).toBeChecked()
})
