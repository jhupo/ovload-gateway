import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import type { ProfileAvatarMetadata } from '../../web/src/api/profile-avatar'
import type { CustomerProfile } from '../../web/src/api/types'
import { mockCustomerWallet } from './customer-usage-fixture'
import { mockWorkspaceSession } from './workspace-fixture'

async function mockProfile(page: Page) {
  await mockWorkspaceSession(page, 'customer')
  await mockCustomerWallet(page)
  await page.route('**/api/v1/engagement/mail-preference', route => route.fulfill({ json: { enabled: true } }))
  const profile: CustomerProfile = {
    id: 'fixture-user',
    tenant_id: 'fixture-tenant',
    display_name: 'Fixture customer',
    email: 'customer@example.invalid',
    status: 'active',
    revision: 1,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    max_concurrency: 4,
    requests_per_minute: 60,
    customer_max_concurrency: 4,
    customer_requests_per_minute: 60,
    email_verified_at: '2026-01-01T00:00:00Z',
  }
  const saves: string[] = []
  await page.route('**/api/v1/profile', (route) => {
    if (route.request().method() === 'PATCH') {
      const headers = route.request().headers()
      expect(headers['if-match']).toBe(`"${profile.revision}"`)
      expect(headers['x-csrf-token']).toBe('fixture-csrf')
      const input = route.request().postDataJSON()
      expect(input).toEqual({ display_name: expect.any(String) })
      profile.display_name = input.display_name
      profile.revision += 1
      saves.push(profile.display_name)
    }
    return route.fulfill({ json: profile })
  })
  return saves
}

const save = (page: Page) => page.getByRole('button', { name: 'Save', exact: true })
const displayName = (page: Page) => page.getByRole('textbox', { name: 'Display name', exact: true })
const summary = (page: Page) => page.getByTestId('profile-summary')

test('profile saves a revisioned display name and reloads it from the server', async ({ page }) => {
  const saves = await mockProfile(page)
  await page.goto('/user/settings')
  await expect(summary(page)).toContainText('Fixture customer')
  await expect(summary(page)).toContainText('$40.00')
  await expect(summary(page)).toContainText('Concurrency limit')
  await expect(page.getByRole('textbox', { name: 'Email', exact: true })).toHaveAttribute('readonly', '')
  await expect(save(page)).toBeDisabled()
  await displayName(page).fill('  Studio operator  ')
  await save(page).click()
  await expect(displayName(page)).toHaveValue('Studio operator')
  await expect(summary(page).getByRole('heading')).toHaveText('Studio operator')
  await expect(save(page)).toBeDisabled()
  expect(saves).toEqual(['Studio operator'])
  await page.reload()
  await expect(displayName(page)).toHaveValue('Studio operator')
})

test('desktop settings navigation protects a dirty display name', async ({ page }) => {
  const saves = await mockProfile(page)
  await page.route('**/api/v1/commerce/redemptions?*', (route) => route.fulfill({ json: { redemptions: [], total: 0 } }))
  await page.goto('/user/settings')
  const navigation = page.getByRole('navigation', { name: 'Settings', exact: true })
  const redeem = navigation.getByRole('link', { name: 'Redeem', exact: true })
  await expect(navigation.getByRole('link', { name: 'Profile', exact: true })).toHaveAttribute('aria-current', 'page')
  await displayName(page).fill('Unsaved profile')
  const confirm = page.getByRole('alertdialog')
  await redeem.click()
  await confirm.getByRole('button', { name: 'Cancel', exact: true }).click()
  await expect(displayName(page)).toHaveValue('Unsaved profile')
  await redeem.click()
  await confirm.getByRole('button', { name: 'Discard changes', exact: true }).click()
  await expect(page).toHaveURL(/\/user\/redeem$/)
  await navigation.getByRole('link', { name: 'Profile', exact: true }).click()
  await expect(displayName(page)).toHaveValue('Fixture customer')
  expect(saves).toEqual([])
})

test('mobile displays and saves a long display name without overflow', async ({ page }) => {
  await mockProfile(page)
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/user/settings')
  const name = '用户'.repeat(35)
  await displayName(page).fill(name)
  await save(page).click()
  await expect(summary(page).getByRole('heading')).toHaveText(name)
  expect(await summary(page).evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('password mismatch focuses confirmation and a valid change uses the separate endpoint', async ({ page }) => {
  await mockProfile(page)
  const requests: unknown[] = []
  const currentValue = 'current-test-password'
  const replacement = 'new-test-password'
  await page.route('**/api/v1/profile/password-change', (route) => {
    requests.push(route.request().postDataJSON())
    expect(route.request().method()).toBe('POST')
    expect(route.request().headers()['if-match']).toBe('"1"')
    return route.fulfill({ status: 409, json: { error: { code: 'fixture.rejected', message: 'Fixture rejection' } } })
  })
  await page.goto('/user/settings')
  const current = page.getByLabel('Current password', { exact: true })
  const next = page.getByLabel('New password', { exact: true })
  const confirmation = page.getByLabel('Confirm password', { exact: true })
  await expect(current).toHaveAttribute('autocomplete', 'current-password')
  await expect(next).toHaveAttribute('autocomplete', 'new-password')
  await expect(confirmation).toHaveAttribute('autocomplete', 'new-password')
  await current.fill(currentValue)
  const visibility = current.locator('..')
  await visibility.getByRole('button', { name: 'Show password', exact: true }).click()
  await expect(current).toHaveAttribute('type', 'text')
  await visibility.getByRole('button', { name: 'Hide password', exact: true }).click()
  await expect(current).toHaveAttribute('type', 'password')
  await next.fill(replacement)
  await confirmation.fill('mismatched-password')
  const submit = page.getByRole('button', { name: 'Change password', exact: true })
  await submit.click()
  await expect(confirmation).toBeFocused()
  await expect(confirmation).toHaveAttribute('aria-invalid', 'true')
  const notice = page.locator('[data-sonner-toast][data-type="error"]')
  await expect(notice).toHaveCount(1)
  await expect(notice).toContainText('Passwords do not match')
  expect(requests).toEqual([])
  await confirmation.fill(replacement)
  await submit.click()
  await expect.poll(() => requests).toEqual([{ current_password: currentValue, new_password: replacement }])
  const browserStorage = await page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }))
  expect(browserStorage).not.toContain(replacement)
})

test('wrong current password does not log out a valid customer session', async ({ page }) => {
  await mockProfile(page)
  await page.route('**/api/v1/profile/password-change', route => route.fulfill({
    status: 401,
    json: { error: { code: 'identity.unauthorized' } },
  }))
  await page.goto('/user/settings')
  await page.getByLabel('Current password', { exact: true }).fill('incorrect-current-password')
  await page.getByLabel('New password', { exact: true }).fill('replacement-password')
  await page.getByLabel('Confirm password', { exact: true }).fill('replacement-password')
  await page.getByRole('button', { name: 'Change password', exact: true }).click()
  await expect(page.getByText('Current password is incorrect.')).toBeVisible()
  await expect(page.getByLabel('Current password', { exact: true })).toBeEnabled()
  await expect(page).toHaveURL(/\/user\/settings$/)
})

test('avatar validation rejects the wrong file type before uploading and sends a revisioned image', async ({ page }) => {
  await mockProfile(page)
  const metadata: ProfileAvatarMetadata = {
    revision: 1, has_avatar: false, url: null, width: null, height: null, updated_at: null,
  }
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jGioAAAAASUVORK5CYII=', 'base64')
  const methods: string[] = []
  await page.route('**/api/v1/profile/avatar', (route) => {
    const request = route.request()
    methods.push(request.method())
    if (request.method() === 'PUT') {
      expect(request.headers()['content-type']).toBe('image/png')
      expect(request.headers()['if-match']).toBe('"1"')
      expect(request.postDataBuffer()).toEqual(png)
      Object.assign(metadata, { revision: 2, has_avatar: true, url: '/api/v1/profile/avatar/image', width: 1, height: 1 })
    }
    if (request.method() === 'DELETE') {
      expect(request.headers()['if-match']).toBe('"2"')
      Object.assign(metadata, { revision: 3, has_avatar: false, url: null, width: null, height: null })
    }
    return route.fulfill({ json: metadata })
  })
  await page.route('**/api/v1/profile/avatar/image?*', (route) => route.fulfill({ contentType: 'image/png', body: png }))
  await page.goto('/user/settings')
  const choose = page.getByRole('button', { name: 'Choose avatar', exact: true })
  await expect(choose).toBeEnabled()
  const rejected = page.waitForEvent('filechooser')
  await choose.press('Enter')
  await (await rejected).setFiles({ name: 'invalid.svg', mimeType: 'image/svg+xml', buffer: Buffer.from('<svg/>') })
  await expect(page.getByText('Only PNG, JPEG, or WebP images are supported')).toBeVisible()
  expect(methods).not.toContain('PUT')
  const chooser = page.waitForEvent('filechooser')
  await choose.click()
  await (await chooser).setFiles({ name: 'avatar.png', mimeType: 'image/png', buffer: png })
  await expect(summary(page).locator('img')).toHaveAttribute('src', '/api/v1/profile/avatar/image?v=2')
  await page.getByRole('button', { name: 'Remove avatar', exact: true }).click()
  await expect(summary(page).locator('img')).toHaveCount(0)
  expect(methods.filter((method) => method !== 'GET')).toEqual(['PUT', 'DELETE'])
})

test('wrong current password keeps a valid profile session', async ({ page }) => {
  await mockProfile(page)
  await page.route('**/api/v1/profile/password-change', route => route.fulfill({
    status: 401, json: { error: { code: 'identity.unauthorized' } },
  }))
  await page.goto('/user/settings')
  await page.getByLabel('Current password', { exact: true }).fill('wrong-password')
  await page.getByLabel('New password', { exact: true }).fill('replacement-password')
  await page.getByLabel('Confirm password', { exact: true }).fill('replacement-password')
  await page.getByRole('button', { name: 'Change password', exact: true }).click()
  await expect(page.getByText('Current password is incorrect.')).toBeVisible()
  await expect(page.getByLabel('Current password', { exact: true })).toBeFocused()
})
