import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import { mockWebsiteSettings } from './settings-api-fixture'

const save = (page: Page) =>
  page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
const registrationTab = (page: Page) =>
  page.getByRole('tab', { name: 'Register & login', exact: true })

test('registration defaults validate across tabs and save the current auth contract', async ({ page }) => {
  const { auth } = await mockWebsiteSettings(page)
  await page.goto('/general-settings')
  await registrationTab(page).click()
  const concurrency = page.getByLabel('Default concurrency', { exact: true })
  const registration = page.getByRole('switch', { name: 'Open registration', exact: true })
  await registration.uncheck()
  await concurrency.fill('0')
  await page.getByRole('tab', { name: 'General', exact: true }).click()
  await expect(save(page)).toBeDisabled()
  await registrationTab(page).click()
  await expect(concurrency).toHaveValue('0')
  await save(page).click()
  await expect(registrationTab(page)).toHaveAttribute('aria-selected', 'true')
  await expect(concurrency).toBeFocused()
  await expect(concurrency).toHaveAttribute('aria-invalid', 'true')
  expect(auth.writes).toHaveLength(0)
  await concurrency.fill('8')
  await page.getByLabel('Registration gift credit', { exact: true }).fill('12.50')
  await save(page).click()
  await expect(save(page)).toBeDisabled()
  expect(auth.writes).toHaveLength(1)
  expect(auth.current()).toMatchObject({
    registration_enabled: false,
    default_user_concurrency: 8,
    default_customer_concurrency: 8,
  })
  expect(Number(auth.current().gift_usd)).toBe(12.5)
  await page.reload()
  await registrationTab(page).click()
  await expect(concurrency).toHaveValue('8')
  await expect(registration).not.toBeChecked()
  await concurrency.fill('9')
  await page.getByRole('button', { name: 'Discard changes', exact: true }).filter({ visible: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Discard changes', exact: true }).click()
  await expect(concurrency).toHaveValue('8')
})

test('normalizes email domains and saves recovery and enabled quick login providers', async ({ page }) => {
  const { auth } = await mockWebsiteSettings(page)
  await page.goto('/general-settings')
  await registrationTab(page).click()
  const whitelist = page.getByLabel('Email whitelist', { exact: true })
  await whitelist.fill('user@example.com')
  await save(page).click()
  await expect(whitelist).toHaveAttribute('aria-invalid', 'true')
  expect(auth.writes).toHaveLength(0)
  await whitelist.fill(' @GMAIL.COM, outlook.com，gmail.com\nmail.example.com ')
  await page.getByRole('switch', { name: 'Allow password recovery', exact: true }).check()
  await page.getByRole('switch', { name: 'GitHub Quick login', exact: true }).check()
  await save(page).click()
  await expect(save(page)).toBeDisabled()
  expect(auth.current()).toMatchObject({
    allowed_domains: ['gmail.com', 'mail.example.com', 'outlook.com'],
    enabled_providers: ['github'],
    recovery_enabled: true,
  })
  await page.reload()
  await registrationTab(page).click()
  await expect(whitelist).toHaveValue('gmail.com\nmail.example.com\noutlook.com')
  await expect(page.getByRole('switch', { name: 'GitHub Quick login', exact: true })).toBeChecked()
})

test('links to the dedicated legal settings route from website settings', async ({ page }) => {
  await mockWebsiteSettings(page)
  await page.goto('/general-settings')
  await registrationTab(page).click()
  await expect(page.getByRole('link', { name: 'Legal documents', exact: true }).filter({ visible: true }).first())
    .toHaveAttribute('href', '/legal-settings')
  await expect(page.getByRole('tab', { name: 'Login agreement', exact: true })).toHaveCount(0)
})
