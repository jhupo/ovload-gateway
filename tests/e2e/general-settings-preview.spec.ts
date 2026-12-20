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
  await expect(page.locator('[data-slot="page-heading"]').getByRole('button')).toHaveText(['Save'])
  await page.route('**/api/admin/v1/legal/documents', (route) =>
    route.fulfill({ json: { revision: 1, required_slugs: [], items: [] } })
  )
  const legal = page.getByRole('tab', { name: 'Legal documents', exact: true })
  await legal.click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Discard changes', exact: true }).click()
  await expect(legal).toHaveAttribute('aria-selected', 'true')
  await registrationTab(page).click()
  await expect(concurrency).toHaveValue('8')
})

test('normalizes email domains and saves password recovery', async ({ page }) => {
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
  await save(page).click()
  await expect(save(page)).toBeDisabled()
  expect(auth.current()).toMatchObject({
    allowed_domains: ['gmail.com', 'mail.example.com', 'outlook.com'],
    recovery_enabled: true,
  })
  await page.reload()
  await registrationTab(page).click()
  await expect(whitelist).toHaveValue('gmail.com\nmail.example.com\noutlook.com')
  await expect(page.getByRole('switch', { name: 'Allow password recovery', exact: true })).toBeChecked()
})

test('edits and prepares to publish a legal draft without exposing its version', async ({ page }) => {
  await mockWebsiteSettings(page)
  const publishedVersion = 'published-v1'
  let draft = {
    revision: 1, version: publishedVersion, category: 'terms', position: 0,
    titles: { zh: 'Terms (ZH)', en: 'Fixture terms' },
    sections: [{
      id: 'intro', level: 2, titles: { zh: 'Intro (ZH)', en: 'Intro' },
      markdown: { zh: 'Body (ZH)', en: 'Body' },
    }],
  }
  await page.route('**/api/admin/v1/legal/documents', (route) => route.fulfill({ json: {
    revision: 1, required_slugs: ['terms'], items: [{
      slug: 'terms', category: draft.category, position: draft.position, draft,
      current_release_id: '5a38b44c-a313-4a23-9ca5-fc82b6cb4a9e', current_version: publishedVersion,
    }],
  } }))
  await page.route('**/api/admin/v1/legal/documents/terms/draft', (route) => {
    const request = route.request()
    expect(request.method()).toBe('PUT')
    expect(request.headers()['if-match']).toBe('"1"')
    const body: Omit<typeof draft, 'revision'> = request.postDataJSON()
    expect(body.version).toMatch(/^[A-Za-z0-9][A-Za-z0-9._+-]{0,39}$/)
    expect(body.version).not.toBe(publishedVersion)
    draft = { ...body, revision: 2 }
    return route.fulfill({ json: draft })
  })

  await page.goto('/general-settings')
  await registrationTab(page).click()
  await page.getByRole('tab', { name: 'Legal documents', exact: true }).click()
  await expect(page).toHaveURL(/\/general-settings\?tab=legal$/)
  await expect(page.getByRole('tab', { name: 'Legal documents' })).toHaveAttribute('aria-selected', 'true')
  const document = page.getByRole('button', { name: /Fixture terms/ })
  await expect(document.getByText('Published', { exact: true })).toBeVisible()
  await expect(document.getByText('Draft', { exact: true })).toBeVisible()
  await expect(page.getByText(publishedVersion, { exact: false })).toHaveCount(0)
  await document.click()
  const editor = page.getByRole('form', { name: 'Edit bilingual draft' })
  await expect(editor.getByLabel('Version', { exact: true })).toHaveCount(0)
  await editor.getByLabel('Document title', { exact: true }).fill('Updated terms')
  await editor.getByRole('button', { name: 'Save', exact: true }).click()
  await expect.poll(() => draft.revision).toBe(2)
  await expect(editor.getByRole('button', { name: 'Save', exact: true })).toBeDisabled()
  await page.getByRole('checkbox', { name: 'Publish this draft: terms' }).click()
  await page.getByRole('button', { name: 'Publish', exact: true }).click()
  await expect(page.getByRole('alertdialog').getByRole('listitem')).toHaveText(['terms'])
})
