import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import { mockIntegration, mockSettings } from './settings-api-fixture'

const secret = 'fixture-smtp-password'
const save = (page: Page) => page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })

async function prepare(page: Page) {
  await mockSettings(page, ['usage.read'])
  const settings = await mockIntegration(page, 'mail', {
    smtpHost: '', smtpPort: '587', smtpUsername: '', smtpUseTls: true,
    senderEmail: '', senderName: '', templates: {},
  })
  await page.goto('/mail-settings')
  return settings
}

test('a slow workspace session resolves from the skeleton into mail settings', async ({ page }) => {
  await mockSettings(page)
  await mockIntegration(page, 'mail', {
    smtpHost: '', smtpPort: '587', smtpUsername: '', smtpUseTls: true,
    senderEmail: '', senderName: '', templates: {},
  })
  const session = Promise.withResolvers<void>()
  await page.route('**/api/admin/v1/session', async (route) => {
    await session.promise
    await route.fallback()
  })
  await page.goto('/mail-settings', { waitUntil: 'domcontentloaded' })
  const placeholder = page.locator('main [data-slot="skeleton"]').first()
  try {
    await expect(placeholder).toBeVisible()
    await expect(page.locator('input[name="smtpHost"]')).toHaveCount(0)
  } finally {
    session.resolve()
  }
  await expect(page.getByLabel('SMTP host', { exact: true })).toBeVisible()
  await expect(placeholder).toHaveCount(0)
})

test('validates SMTP fields and sends the password only in the write request', async ({ page }) => {
  const settings = await prepare(page)
  const host = page.getByLabel('SMTP host', { exact: true })
  const password = page.getByLabel('SMTP password or app password', { exact: true })
  await host.fill('https://smtp.example.com')
  await save(page).click()
  await expect(host).toHaveAttribute('aria-invalid', 'true')
  expect(settings.writes).toHaveLength(0)
  await host.fill('SMTP.EXAMPLE.COM')
  await page.getByLabel('Sender email', { exact: true }).fill('sender@example.com')
  await password.fill(secret)
  settings.fail(true)
  await save(page).click()
  await expect(save(page)).toBeEnabled()
  await expect(password).toHaveValue(secret)
  expect(settings.current().revision).toBe(1)
  settings.fail(false)
  await save(page).click()
  await expect(password).toHaveValue('')
  expect(settings.writes).toHaveLength(2)
  expect(settings.writes[1]).toMatchObject({
    values: { smtpHost: 'smtp.example.com', senderEmail: 'sender@example.com' },
    secrets: { smtpPassword: secret },
  })
  expect(JSON.stringify(settings.current())).not.toContain(secret)
  await page.reload()
  await expect(host).toHaveValue('smtp.example.com')
  await expect(password).toHaveValue('')
  expect(await page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }))).not.toContain(secret)
})

test('edits, saves and reloads an email template independently of SMTP fields', async ({ page }) => {
  const settings = await prepare(page)
  const templates = page.getByRole('tab', { name: 'Email templates', exact: true })
  await templates.click()
  const subject = page.getByLabel('Email subject', { exact: true })
  await subject.fill('Workspace verification {{site_name}}')
  await save(page).click()
  await expect(save(page)).toBeDisabled()
  expect(JSON.stringify(settings.writes[0])).toContain('Workspace verification')
  await page.reload()
  await templates.click()
  await expect(subject).toHaveValue('Workspace verification {{site_name}}')
})
