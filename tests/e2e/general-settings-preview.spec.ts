import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import { mockWebsiteSettings } from './settings-api-fixture'

const save = (page: Page) =>
  page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
const basicTab = (page: Page) =>
  page.getByRole('tab', { name: 'General', exact: true })

test('Basic validates both settings sections before saving together', async ({ page }) => {
  const { auth, site } = await mockWebsiteSettings(page)
  await page.goto('/general-settings?tab=login')
  await expect(basicTab(page)).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByRole('tab', { name: 'Register & login' })).toHaveCount(0)
  const concurrency = page.getByLabel('Default concurrency', { exact: true })
  const registration = page.getByRole('switch', { name: 'Open registration', exact: true })
  const gift = page.getByLabel('Registration gift credit', { exact: true })
  await expect(gift).toHaveValue('0')
  await expect(save(page)).toBeDisabled()
  await page.getByLabel('Site name', { exact: true }).fill('Updated Gateway')
  await registration.uncheck()
  await concurrency.fill('0')
  await save(page).click()
  await expect(concurrency).toBeFocused()
  await expect(concurrency).toHaveAttribute('aria-invalid', 'true')
  expect(auth.writes).toHaveLength(0)
  expect(site.writes).toHaveLength(0)
  await concurrency.fill('8')
  await gift.fill('12.50')
  await save(page).click()
  await expect(save(page)).toBeDisabled()
  await expect(page.locator('[data-sonner-toast][data-type="success"]').getByText('Website settings saved')).toHaveCount(1)
  expect(site.writes).toHaveLength(1)
  expect(auth.writes).toHaveLength(1)
  expect(auth.current()).toMatchObject({
    registration_enabled: false,
    default_user_concurrency: 8,
    default_customer_concurrency: 8,
  })
  expect(Number(auth.current().gift_usd)).toBe(12.5)
  await page.reload()
  await expect(gift).toHaveValue('12.5')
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
  await basicTab(page).click()
  await expect(page).toHaveURL(/\/general-settings$/)
  await expect(concurrency).toHaveValue('8')
})

test('normalizes email domains and saves password recovery', async ({ page }) => {
  const { auth } = await mockWebsiteSettings(page)
  await page.goto('/general-settings')
  const whitelist = page.getByLabel('Email whitelist', { exact: true })
  await whitelist.fill('user@example.com')
  await save(page).click()
  await expect(whitelist).toHaveAttribute('aria-invalid', 'true')
  expect(auth.writes).toHaveLength(0)
  await whitelist.press('Backspace')
  await expect(whitelist).not.toHaveAttribute('aria-invalid', 'true')
  await whitelist.fill(' @GMAIL.COM ')
  await whitelist.press('Enter')
  await whitelist.dispatchEvent('paste', {
    clipboardData: await page.evaluateHandle(() => {
      const data = new DataTransfer()
      data.setData('text/plain', 'outlook.com，gmail.com\nremove.example.com')
      return data
    }),
  })
  await page.getByRole('button', { name: 'Remove remove.example.com', exact: true }).click()
  await page.getByRole('switch', { name: 'Allow password recovery', exact: true }).check()
  await whitelist.fill('mail.example.com')
  await save(page).click()
  await expect(save(page)).toBeDisabled()
  expect(auth.current()).toMatchObject({
    allowed_domains: ['gmail.com', 'mail.example.com', 'outlook.com'],
    recovery_enabled: true,
  })
  await page.reload()
  await expect(whitelist).toHaveValue('')
  for (const domain of ['gmail.com', 'mail.example.com', 'outlook.com']) {
    await expect(page.getByRole('button', { name: `Remove ${domain}`, exact: true })).toBeVisible()
  }
  await expect(page.getByRole('switch', { name: 'Allow password recovery', exact: true })).toBeChecked()
})

test('shared Save validates legal edits and keeps them after publication fails', async ({ page }) => {
  await mockWebsiteSettings(page)
  const job = 'fc2dc70e-5423-4fd5-9730-5727eadd9a46'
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
    expect(body.titles).toEqual({ zh: 'Updated terms', en: 'Updated terms' })
    draft = { ...body, revision: 2 }
    return route.fulfill({ json: draft })
  })
  await page.route('**/api/admin/v1/legal/publications', (route) => {
    expect(route.request().postDataJSON()).toEqual({
      drafts: [{ slug: 'terms', revision: 2 }], required_slugs: ['terms'],
    })
    return route.fulfill({ status: 202, json: { id: job, status: 'pending', error: null } })
  })
  await page.route(`**/api/admin/v1/legal/publications/${job}`, (route) =>
    route.fulfill({ json: { id: job, status: 'failed', error: 'invalid_markdown' } })
  )

  await page.goto('/general-settings')
  await page.getByRole('tab', { name: 'Legal documents', exact: true }).click()
  await expect(page).toHaveURL(/\/general-settings\?tab=legal$/)
  await expect(page.getByRole('tab', { name: 'Legal documents' })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByText(publishedVersion, { exact: false })).toHaveCount(0)
  const title = page.getByRole('textbox', { name: 'Document name' })
  await expect(title).toHaveValue('Fixture terms')
  await expect(page.getByRole('textbox', { name: 'Route slug' })).toHaveAttribute('readonly', '')
  await title.fill('')
  await page.getByRole('button', { name: '中文', exact: true }).click()
  await title.fill('')
  await save(page).click()
  await expect(title).toHaveAttribute('aria-invalid', 'true')
  expect(draft.revision).toBe(1)
  await page.getByRole('button', { name: 'EN', exact: true }).click()
  await title.fill('Updated terms')
  await save(page).click()
  await expect(page.getByText('Invalid Markdown content', { exact: true })).toBeVisible()
  await expect.poll(() => draft.revision).toBe(2)
  await expect(title).toHaveValue('Updated terms')
  await expect(save(page)).toBeEnabled()
})
