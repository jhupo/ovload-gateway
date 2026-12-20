import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import { defaultSite, mockWebsiteSettings } from './settings-api-fixture'

const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/X1QAAAAASUVORK5CYII=', 'base64')
const save = (page: Page) => page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
async function leaveAndReturnToGeneral(page: Page) {
  await page.route('**/api/admin/v1/legal/documents', (route) =>
    route.fulfill({ json: { revision: 1, required_slugs: [], items: [] } })
  )
  const legal = page.getByRole('tab', { name: 'Legal documents', exact: true })
  await legal.click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Discard changes', exact: true }).click()
  await expect(legal).toHaveAttribute('aria-selected', 'true')
  await page.getByRole('tab', { name: 'General', exact: true }).click()
  await expect(page.getByLabel('Site name', { exact: true })).toHaveValue(defaultSite.name)
}

declare global {
  interface Window {
    pendingLogoReads: (() => void)[]
  }
}

test('checks image type, supports discard and uploads only the confirmed PNG', async ({ page }) => {
  await mockWebsiteSettings(page)
  const uploads: Buffer[] = []
  await page.route('**/api/admin/v1/site-settings/logo', (route) => {
    const request = route.request()
    expect(request.method()).toBe('PUT')
    expect(request.headers()['if-match']).toBe('"1"')
    expect(request.headers()['content-type']).toBe('image/png')
    const body = request.postDataBuffer()
    if (body) uploads.push(body)
    return route.fulfill({ json: {
      ...defaultSite, revision: 2, logo_width: 1, logo_height: 1, logo_url: '/api/v1/site-settings/logo?revision=2',
    } })
  })
  await page.route('**/api/v1/site-settings/logo?*', (route) => route.fulfill({ contentType: 'image/png', body: png }))
  await page.goto('/general-settings')
  await expect(page.getByLabel('Site name', { exact: true })).toHaveValue(defaultSite.name)
  const input = page.locator('input[type=file]')
  const image = page.locator('#site-logo img')
  await input.setInputFiles({ name: 'wrong.svg', mimeType: 'image/svg+xml', buffer: Buffer.from('<svg><rect></svg>') })
  await expect(page.getByText('Choose a valid PNG / JPG / SVG image, up to 300 KiB').first()).toBeVisible()
  await expect(image).toHaveCount(0)
  await expect(save(page)).toBeDisabled()

  await input.setInputFiles({ name: 'logo.png', mimeType: 'image/png', buffer: png })
  await expect(image).toBeVisible()
  await expect(save(page)).toBeEnabled()
  await leaveAndReturnToGeneral(page)
  await expect(image).toHaveCount(0)
  expect(uploads).toHaveLength(0)

  await input.setInputFiles({ name: 'logo.png', mimeType: 'image/png', buffer: png })
  await expect(save(page)).toBeEnabled()
  await save(page).click()
  await expect(image).toHaveAttribute('src', '/api/v1/site-settings/logo?revision=2')
  expect(uploads).toEqual([png])
})

test('rasterizes an SVG logo and updates the tab metadata after saving', async ({ page }) => {
  const { site } = await mockWebsiteSettings(page)
  const logo = '/api/v1/site-settings/logo?revision=3'
  await page.route('**/api/v1/site-settings/logo?*', (route) => route.fulfill({ contentType: 'image/png', body: png }))
  await page.route('**/api/admin/v1/site-settings/logo', (route) => {
    const request = route.request()
    expect(request.method()).toBe('PUT')
    expect(request.headers()['if-match']).toBe('"2"')
    expect(request.headers()['content-type']).toBe('image/png')
    const body = request.postDataBuffer()!
    expect(body.subarray(0, 8)).toEqual(png.subarray(0, 8))
    expect(body.readUInt32BE(16)).toBe(256)
    expect(body.readUInt32BE(20)).toBe(256)
    return route.fulfill({ json: {
      ...site.current(), revision: 3, logo_width: 256, logo_height: 256, logo_url: logo,
    } })
  })

  await page.goto('/general-settings')
  await expect(page).toHaveTitle(defaultSite.name)
  const icon = page.locator('head link[rel="icon"]')
  await expect(icon).toHaveCount(1)
  await expect(icon).toHaveAttribute('href', '/images/favicon.svg')
  await page.getByLabel('Site name', { exact: true }).fill('Updated Gateway')
  await page.locator('input[type=file]').setInputFiles({
    name: 'logo.svg',
    mimeType: '',
    buffer: Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="red"/></svg>'),
  })
  await expect(page.locator('#site-logo img')).toBeVisible()
  await save(page).click()
  await expect(page).toHaveTitle('Updated Gateway')
  await expect(icon).toHaveCount(1)
  await expect(icon).toHaveAttribute('href', logo)
  await expect(icon).not.toHaveAttribute('media', /.+/)
  await expect(icon).not.toHaveAttribute('type', /.+/)
})

test('discard cancels a pending read and a late result cannot replace a newer logo', async ({ page }) => {
  await mockWebsiteSettings(page)
  await page.addInitScript(() => {
    const read = Blob.prototype.arrayBuffer
    window.pendingLogoReads = []
    Blob.prototype.arrayBuffer = function () {
      if (this.size !== 12 || this.type !== '') return read.call(this)
      return new Promise((resolve, reject) => {
        window.pendingLogoReads.push(() => { void read.call(this).then(resolve, reject) })
      })
    }
  })
  await page.goto('/general-settings')
  await expect(page.getByLabel('Site name', { exact: true })).toHaveValue(defaultSite.name)
  const input = page.locator('input[type=file]')
  const image = page.locator('#site-logo img')
  const select = async (index: number) => {
    await input.setInputFiles({ name: 'logo-' + index + '.png', mimeType: 'image/png', buffer: png })
    await expect.poll(() => page.evaluate(() => window.pendingLogoReads.length)).toBe(index + 1)
  }
  const release = (index: number) => page.evaluate((readIndex) => window.pendingLogoReads[readIndex](), index)

  await select(0)
  await expect(save(page)).toBeDisabled()
  await leaveAndReturnToGeneral(page)
  await release(0)
  await expect(image).toHaveCount(0)
  await expect(save(page)).toBeDisabled()

  await select(1)
  await select(2)
  await release(2)
  await expect(image).toBeVisible()
  const activeSource = await image.getAttribute('src')
  if (!activeSource) throw new Error('No logo preview')
  await release(1)
  await expect(image).toHaveAttribute('src', activeSource)
})
