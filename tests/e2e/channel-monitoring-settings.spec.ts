import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import type { PageSettingsValues, SettingsDocument } from '../../web/src/api/workspace-settings'
import { mockWorkspaceSession } from './workspace-fixture'

const groupId = 'grp_' + '1'.repeat(32)

async function prepareMonitoring(page: Page) {
  await mockWorkspaceSession(page, 'management', [
    'security.settings.manage',
    'provider_accounts.read',
  ])
  let failed = false
  let writeCount = 0
  let saved: SettingsDocument<PageSettingsValues> = {
    revision: 1,
    updated_at: '2026-01-01T00:00:00Z',
    values: {
      channelStatusEnabled: true,
      lotteryEnabled: false,
      monitoring: {
        version: 1,
        thresholds: {
          samples: '50',
          errorWarning: '5',
          errorCritical: '10',
          ttftTarget: '500',
          ttftWarning: '1000',
          ttftCritical: '2000',
          cacheWarning: '50',
          cacheCritical: '25',
        },
        groupIds: [],
        ignoredErrors: [],
      },
    },
  }
  await page.route('**/api/admin/account-groups?*', (route) => route.fulfill({
    json: {
      items: [{
        id: groupId, name: 'OpenAI Standard', providerCounts: { openai: 1 },
        enabled: true, visibility: 'public', memberCount: 1,
      }],
      page: { page: 1, pageSize: 200, total: 1, totalPages: 1 },
      configRevision: 1,
    },
  }))
  await page.route('**/api/admin/v1/workspace/settings/pages', (route) => {
    const request = route.request()
    if (request.method() === 'PATCH') {
      writeCount += 1
      if (failed) {
        return route.fulfill({
          status: 503, json: { error: { code: 'identity.unavailable' } },
        })
      }
      expect(request.headers()['if-match']).toBe(`"${saved.revision}"`)
      saved = {
        ...saved,
        revision: saved.revision + 1,
        values: request.postDataJSON().values,
      }
    }
    return route.fulfill({ json: saved })
  })
  await page.goto('/page-settings')
  return {
    fail: () => { failed = true },
    recover: () => { failed = false },
    read: () => saved,
    writes: () => writeCount,
  }
}

test('saves thresholds through the settings API and restores them after reload', async ({ page }) => {
  const settings = await prepareMonitoring(page)
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  const samples = page.getByRole('spinbutton', { name: 'Minimum samples', exact: true })
  await expect(samples).toHaveValue('50')
  await expect(save).toBeDisabled()
  await samples.fill('0')
  await save.click()
  await expect(samples).toHaveAttribute('aria-invalid', 'true')
  await expect(samples).toBeFocused()
  expect(settings.writes()).toBe(0)
  await samples.fill('75')
  await save.click()
  await expect(save).toBeDisabled()
  expect(settings.read().values.monitoring.thresholds.samples).toBe('75')
  expect(settings.read().revision).toBe(2)
  await page.reload()
  await expect(samples).toHaveValue('75')
})

test('keeps the draft when the write fails and retries with its original revision', async ({ page }) => {
  const settings = await prepareMonitoring(page)
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  const samples = page.getByRole('spinbutton', { name: 'Minimum samples', exact: true })
  await samples.fill('81')
  settings.fail()
  await save.click()
  const retry = page.getByRole('button', { name: 'Retry', exact: true }).filter({ visible: true }).first()
  await expect(retry).toBeVisible()
  await expect(samples).toHaveValue('81')
  expect(settings.read().revision).toBe(1)
  settings.recover()
  await retry.click()
  await expect(save).toBeDisabled()
  expect(settings.read().values.monitoring.thresholds.samples).toBe('81')
})
