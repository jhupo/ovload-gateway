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

test('saves channel visibility without changing hidden thresholds', async ({ page }) => {
  const settings = await prepareMonitoring(page)
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  const status = page.getByRole('switch', { name: 'Channel status page', exact: true })
  const thresholds = settings.read().values.monitoring.thresholds
  await expect(status).toBeChecked()
  await expect(page.locator('input[name^="thresholds."]')).toHaveCount(0)
  await expect(save).toBeDisabled()
  await status.uncheck()
  await save.click()
  await expect.poll(() => settings.read().revision).toBe(2)
  await expect(save).toBeDisabled()
  expect(settings.read().values).toMatchObject({
    channelStatusEnabled: false,
    monitoring: { thresholds },
  })
  await page.reload()
  await expect(status).toBeVisible()
  await expect(status).not.toBeChecked()
})

test('keeps the draft when the write fails and retries with its original revision', async ({ page }) => {
  const settings = await prepareMonitoring(page)
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  const groups = page.getByTestId('channel-monitoring-groups')
  await groups.getByRole('button', { name: 'Add monitoring group', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('combobox').click()
  await page.getByRole('option', { name: 'OpenAI Standard', exact: true }).click()
  await dialog.getByRole('button', { name: 'Add to draft', exact: true }).click()
  settings.fail()
  await save.click()
  const retry = page.getByRole('button', { name: 'Retry', exact: true }).filter({ visible: true }).first()
  await expect(retry).toBeVisible()
  await expect(groups.getByRole('table').getByText('OpenAI Standard', { exact: true })).toBeVisible()
  expect(settings.read().revision).toBe(1)
  settings.recover()
  await retry.click()
  await expect.poll(() => settings.read().revision).toBe(2)
  await expect(save).toBeDisabled()
  expect(settings.writes()).toBe(2)
  expect(settings.read().values.monitoring.groupIds).toEqual([groupId])
})
