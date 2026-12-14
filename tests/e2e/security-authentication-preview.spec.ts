import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import { mockRevisioned, mockSettings, settingsRecord } from './settings-api-fixture'

async function prepare(page: Page) {
  await mockSettings(page)
  const settings = await mockRevisioned(page, '/security-settings', {
    revision: 1,
    values: {
      accessTokenMinutes: 30, refreshTokenDays: 30, stepUpVerification: false,
      humanVerification: false, captchaSiteKey: 'fixture-site-key',
      authRateLimit: 60, invalidAuthThreshold: 5, invalidAuthBlockMinutes: 15,
      invalidAuthProtection: true, accessBlock: false, identityBindingEnabled: false, pendingIdentityHours: 24,
      providers: {
        github: { clientId: '', callbackUrl: '' },
        google: { clientId: '', callbackUrl: '' },
        linuxdo: { clientId: '', callbackUrl: '' },
      },
    },
    hasSecrets: {},
  }, (snapshot, payload) => {
    if (!payload || typeof payload !== 'object' || !('values' in payload) || !('secrets' in payload)) throw new Error('Missing security fields')
    return { ...snapshot, values: { ...snapshot.values, ...settingsRecord(payload.values) }, hasSecrets: { captchaSecretKey: true } }
  })
  let generated = false
  const key = 'fixture-management-key'
  await page.route('**/api/admin/v1/security-settings/admin-key', (route) => {
    if (route.request().method() === 'POST') {
      expect(route.request().headers()['x-csrf-token']).toBe('fixture-csrf')
      generated = true
      return route.fulfill({ json: { key } })
    }
    return route.fulfill({ json: { exists: generated, expiresAt: null } })
  })
  await page.goto('/security-authentication')
  return { settings, key }
}

test('validates limits and retries security edits against the original revision', async ({ page }) => {
  const { settings } = await prepare(page)
  const idle = page.getByLabel('Idle timeout (0 disables)', { exact: true })
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  await idle.fill('43201')
  await save.click()
  await expect(page.getByText('请输入 0 至 43200 之间的整数')).toBeVisible()
  expect(settings.writes).toHaveLength(0)
  await idle.fill('60')
  settings.fail(true)
  await save.click()
  await expect(save).toBeEnabled()
  await expect(idle).toHaveValue('60')
  expect(settings.current().revision).toBe(1)
  settings.fail(false)
  await save.click()
  await expect(save).toBeDisabled()
  expect(settings.writes[1]).toMatchObject({ values: { accessTokenMinutes: 60 }, secrets: {} })
  await page.reload()
  await expect(idle).toHaveValue('60')
})

test('shows a newly generated administrator key once', async ({ page }) => {
  const { key } = await prepare(page)
  await page.getByRole('button', { name: 'Generate key', exact: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Generate key', exact: true }).click()
  const secret = page.getByRole('dialog', { name: 'Administrator key generated' })
  await expect(secret.getByLabel('Administrator key generated', { exact: true })).toHaveValue(key)
  await page.keyboard.press('Escape')
  await expect(secret).toBeHidden()
  await page.reload()
  await expect(page.getByRole('button', { name: 'Regenerate', exact: true })).toBeVisible()
  expect(await page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }))).not.toContain(key)
})
