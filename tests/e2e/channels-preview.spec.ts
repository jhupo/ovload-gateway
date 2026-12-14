import { expect, test } from '../../web/node_modules/@playwright/test'
import type { PageSettingsValues, SettingsDocument } from '../../web/src/api/workspace-settings'
import { mockGatewaySettings } from './gateway-settings-api-fixture'
import { matchApi, mockManagementDirectory, observedAt } from './management-directory-fixture'

test('gateway configuration opens at its settings route', async ({ page }) => {
  await mockGatewaySettings(page)
  await page.goto('/gateway-settings')
  await expect(page).toHaveURL(/\/gateway-settings$/)
  await expect(page.getByRole('heading', { name: 'Gateway settings', exact: true })).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('channel status configuration fits the mobile page settings route', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await mockManagementDirectory(page)
  const settings: SettingsDocument<PageSettingsValues> = {
    revision: 1, updated_at: observedAt,
    values: { channelStatusEnabled: true, lotteryEnabled: false, monitoring: {
      version: 1, groupIds: [], ignoredErrors: [], thresholds: {
        samples: '50', errorWarning: '5', errorCritical: '10', ttftTarget: '500',
        ttftWarning: '1000', ttftCritical: '2000', cacheWarning: '50', cacheCritical: '25',
      },
    } },
  }
  await page.route(matchApi('/api/admin/v1/workspace/settings/pages'), route => route.fulfill({ json: settings }))
  await page.goto('/page-settings')
  await expect(page).toHaveURL(/\/page-settings$/)
  await expect(page.getByRole('heading', { name: 'Page switches', exact: true })).toBeVisible()
  await expect(page.getByRole('switch', { name: 'Channel status page', exact: true })).toBeChecked()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})
