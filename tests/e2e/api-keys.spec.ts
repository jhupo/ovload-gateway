import { expect, test } from '../../web/node_modules/@playwright/test'
import type { ListedModelKey } from '../../web/src/api/model-keys'
import { mockWorkspaceSession } from './workspace-fixture'

test.beforeEach(async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' })
})

test('sorts, filters and jumps between server pages of API keys', async ({ page }) => {
  const session = await mockWorkspaceSession(page, 'customer')
  const keys = Array.from({ length: 24 }, (_, index): ListedModelKey => ({
    id: String(index),
    tenant_id: session.tenant_id!,
    user_id: session.user_id!,
    group_id: index % 2 ? 'group-1' : 'group-2',
    billing_source: index === 0 ? 'subscription' : 'wallet',
    group_name: index % 2 ? 'Studio' : 'Workspace',
    group_platform: index % 2 ? 'claude' : 'openai',
    label: index % 2 ? 'Development' : 'Production',
    retail_multiplier_bps: 12_500,
    today_usd: '2.50',
    lifetime_usd: '10.00',
    name: `Fixture ${String(index).padStart(2, '0')}`,
    prefix: `sk-prefix-${index}`,
    enabled: index % 2 === 1,
    limits: { max_concurrency: 4, requests_per_minute: 60 },
    expires_at: null,
    revoked_at: null,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    revision: 1,
  }))
  await page.route('**/api/v1/api-key-groups', (route) => route.fulfill({
    json: { items: [{ id: 'group-1', name: 'Studio' }, { id: 'group-2', name: 'Workspace' }] },
  }))
  await page.route('**/api/v1/api-keys?*', (route) => {
    const params = new URL(route.request().url()).searchParams
    const q = params.get('q') ?? ''
    const size = Number(params.get('size'))
    const current = Number(params.get('page'))
    const filtered = keys.filter((key) =>
      `${key.name} ${key.prefix}`.toLowerCase().includes(q.toLowerCase()) &&
      (!params.has('group') || key.group_id === params.get('group')) &&
      (!params.has('status') || (key.enabled ? 'active' : 'disabled') === params.get('status')) &&
      (!params.has('billing') || key.billing_source === params.get('billing'))
    )
    if (params.get('sort') === 'name' && params.get('desc') === 'true') filtered.reverse()
    return route.fulfill({
      json: { items: filtered.slice((current - 1) * size, current * size), total: filtered.length, page: current },
    })
  })
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/user/api-keys')
  const table = page.getByRole('table', { name: 'API keys', exact: true })
  await expect(table.locator('tbody tr')).toHaveCount(10)
  await expect(table.getByText('Subscription', { exact: true })).toBeVisible()
  await expect(table.getByText('Today $2.50').first()).toBeVisible()

  const first = table.getByRole('row').filter({ hasText: 'Fixture 00' })
  const group = first.getByText('Workspace', { exact: true })
  expect(await group.evaluate((node) => node.clientWidth >= node.scrollWidth)).toBe(true)
  const platformIcon = first.getByRole('img', { name: 'OpenAI' })
  await expect(platformIcon).toHaveAttribute('src', '/images/providers/openai.svg')
  await expect.poll(() => platformIcon.evaluate((node) => node instanceof HTMLImageElement && node.naturalWidth > 0)).toBe(true)
  await expect(table.getByRole('img', { name: 'Claude' }).first()).toBeVisible()
  const actions = first.getByRole('cell').last()
  const examples = actions.getByRole('link', { name: 'API request examples: Fixture 00' })
  const menu = actions.getByRole('button', { name: 'Key actions: Fixture 00' })
  await expect(actions.getByRole('button')).toHaveCount(2)
  await expect(actions.getByRole('button', { name: /Export to CC Switch/ })).toBeDisabled()
  await expect(examples).toBeInViewport({ ratio: 1 })
  await expect(menu).toBeInViewport({ ratio: 1 })
  expect((await examples.boundingBox())?.width).toBe(32)
  expect((await menu.boundingBox())?.width).toBe(32)
  expect((await actions.boundingBox())?.width).toBeLessThanOrEqual(117)
  expect(await actions.evaluate((cell) => {
    const style = getComputedStyle(cell)
    return {
      position: style.position,
      leftBorder: style.borderLeftWidth,
      shadow: style.boxShadow,
      background: style.backgroundColor,
    }
  })).toEqual({
    position: 'static',
    leftBorder: '0px',
    shadow: 'none',
    background: 'rgba(0, 0, 0, 0)',
  })
  await page.setViewportSize({ width: 1280, height: 720 })
  await expect(menu).toBeInViewport({ ratio: 1 })
  await expect(first.getByText('Disabled', { exact: true })).toBeInViewport({ ratio: 1 })
  await page.setViewportSize({ width: 1440, height: 900 })
  await expect(table.getByRole('columnheader', { name: 'Billing', exact: true })).toBeVisible()
  const concurrency = table.getByRole('columnheader', { name: 'Concurrency', exact: true })
  expect((await concurrency.boundingBox())?.width).toBeLessThan(128)
  await expect(table.getByRole('columnheader', { name: 'Key', exact: true })).toBeVisible()
  await expect(first.getByRole('button', { name: 'Copy key: Fixture 00' })).toBeVisible()
  await menu.press('Enter')
  await page.getByRole('menuitem', { name: 'Edit key', exact: true }).press('Enter')
  const editDialog = page.getByRole('dialog', { name: 'Edit key', exact: true })
  await expect(editDialog.getByRole('textbox', { name: 'Name', exact: true })).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(menu).toBeFocused()
  await menu.press('Enter')
  await page.getByRole('menuitem', { name: 'Revoke key', exact: true }).press('Enter')
  const cancelRevoke = page.getByRole('alertdialog').getByRole('button', { name: 'Cancel' })
  await expect(cancelRevoke).toBeFocused()
  await cancelRevoke.click()
  await expect(menu).toBeFocused()
  await examples.click()
  await expect(page).toHaveURL(/\/user\/developer#quick-start$/)
  await expect(page.locator('#quick-start')).toBeInViewport()
  await page.goto('/user/api-keys')
  await expect(table.locator('tbody tr')).toHaveCount(10)

  await page.getByRole('button', { name: /Go to page 3/ }).click()
  await expect(table.locator('tbody tr')).toHaveCount(4)
  await expect(table).toContainText('Fixture 23')
  await page.getByRole('combobox', { name: 'Rows per page' }).click()
  await page.getByRole('option', { name: '20', exact: true }).click()
  await expect(table.locator('tbody tr')).toHaveCount(20)
  await page.getByRole('button', { name: 'Group', exact: true }).click()
  await page.getByRole('option', { name: 'Studio' }).click()
  await page.keyboard.press('Escape')
  await expect(table.locator('tbody tr')).toHaveCount(12)
  await page.getByRole('button', { name: 'Status', exact: true }).first().click()
  await page.getByRole('option', { name: 'Active', exact: true }).click()
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Billing', exact: true }).click()
  await page.getByRole('option', { name: 'Wallet balance', exact: true }).click()
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Name', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Desc' }).click()
  await expect(table.locator('tbody tr').first()).toContainText('Fixture 23')
  const search = page.getByRole('textbox', { name: 'Search name or key prefix…' })
  await search.fill('sk-prefix-23')
  await expect(table.locator('tbody tr')).toHaveCount(1)
  await expect(table).toContainText('Fixture 23')
  await search.fill('unmatched')
  await expect(page.getByText('No results found.', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Reset' }).click()
  await page.setViewportSize({ width: 320, height: 730 })
  const list = page.getByRole('list', { name: 'API keys' })
  await expect(list).toBeVisible()
  const mobileRow = list.getByRole('listitem').first()
  const mobileMenu = mobileRow.getByRole('button', { name: /Key actions/ })
  const mobileExamples = mobileRow.getByRole('link', { name: /API request examples/ })
  await expect(mobileRow.getByRole('button', { name: /Copy key:/ })).toBeVisible()
  await expect(mobileExamples).toBeVisible()
  expect((await mobileExamples.boundingBox())?.width).toBe(44)
  expect((await mobileMenu.boundingBox())?.width).toBe(44)
  await mobileMenu.click()
  await expect(page.getByRole('menuitem', { name: 'Edit key', exact: true })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(mobileMenu).toBeFocused()
  await mobileMenu.click()
  await page.getByRole('menuitem', { name: 'Edit key', exact: true }).click()
  await expect(editDialog.getByRole('textbox', { name: 'Name', exact: true })).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(mobileMenu).toBeFocused()
  await mobileMenu.click()
  await expect(page.getByRole('menuitem', { name: 'Rotate key', exact: true })).toBeVisible()
  await expect(page.getByRole('menuitem', { name: /Copy/ })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(mobileMenu).toBeFocused()
  await expect(page.getByText('Page 1 of 2', { exact: true }).filter({ visible: true })).toBeVisible()
  await page.getByRole('button', { name: 'Next page' }).scrollIntoViewIfNeeded()
  await expect(page.getByRole('button', { name: 'Next page' })).toBeInViewport()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('validates the form and sends an idempotent key creation request', async ({ page }) => {
  const session = await mockWorkspaceSession(page, 'customer')
  let created: ListedModelKey | null = null
  const requests: string[] = []
  await page.route('**/api/v1/api-key-groups', (route) => route.fulfill({
    json: { items: [{ id: 'group-1', name: 'Test access' }] },
  }))
  await page.route('**/api/v1/api-keys?*', (route) => route.fulfill({
    json: { items: created ? [created] : [], total: created ? 1 : 0, page: 1 },
  }))
  await page.route('**/api/v1/api-keys', (route) => {
    requests.push(route.request().headers()['idempotency-key'])
    const input = route.request().postDataJSON()
    expect(input).toMatchObject({
      name: 'Local client',
      group_id: 'group-1',
      limits: { max_concurrency: 4, requests_per_minute: 60 },
    })
    created = {
      ...input,
      id: 'fixture-key',
      tenant_id: session.tenant_id!,
      user_id: session.user_id!,
      billing_source: 'wallet',
      group_name: 'Test access',
      group_platform: null,
      label: null,
      retail_multiplier_bps: 10_000,
      today_usd: '0',
      lifetime_usd: '0',
      prefix: 'fixture-prefix',
      created_at: '2026-01-01T00:00:00Z',
      updated_at: '2026-01-01T00:00:00Z',
      revision: 1,
      revoked_at: null,
      enabled: true,
    }
    return route.fulfill({
      json: { key: created, secret: 'fixture-only-secret', secret_disclosed: true, replayed: false },
    })
  })
  await page.goto('/user/api-keys')
  await page.getByRole('button', { name: 'Create key', exact: true }).click()
  const editor = page.getByRole('dialog', { name: 'Create key', exact: true })
  const submit = editor.getByRole('button', { name: 'Create key', exact: true })
  await page.setViewportSize({ width: 844, height: 390 })
  await expect(submit).toBeInViewport({ ratio: 1 })
  await page.setViewportSize({ width: 1280, height: 720 })
  await submit.click()
  await expect(editor.getByRole('textbox', { name: 'Name', exact: true })).toBeFocused()
  await expect(page.locator('[data-sonner-toast][data-type="error"]:not([data-removed="true"])').getByText('Enter a name up to 128 bytes, without control characters.')).toBeVisible()
  expect(requests).toHaveLength(0)
  await editor.getByRole('textbox', { name: 'Name', exact: true }).fill('Local client')
  await submit.click()
  const issued = page.getByRole('dialog', { name: 'New API key' })
  await expect(issued.getByRole('textbox', { name: 'API key' })).toHaveValue('fixture-only-secret')
  const ccsImport = issued.getByRole('link', { name: 'Import to CC Switch' })
  const issuedLink = new URL((await ccsImport.getAttribute('href'))!)
  expect(issuedLink.protocol).toBe('ccswitch:')
  expect(issuedLink.searchParams.get('app')).toBe('codex')
  expect(issuedLink.searchParams.get('endpoint')).toMatch(/\/v1$/)
  expect(issuedLink.searchParams.get('apiKey')).toBe('fixture-only-secret')
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  const copy = issued.getByRole('button', { name: 'Copy full key' })
  await copy.click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('fixture-only-secret')
  expect(requests).toEqual([expect.stringMatching(/^[a-f0-9-]{36}$/)])
  await page.keyboard.press('Escape')
  await expect(page.getByRole('table')).toContainText('Local client')
  await expect(page.locator('a[href^=\"ccswitch:\"]')).toHaveCount(1)
  await page.evaluate(() => navigator.clipboard.writeText('sentinel'))
  const fullCopy = page.getByRole('button', { name: 'Copy full key: Local client' })
  await fullCopy.click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('fixture-only-secret')
  await page.reload()
  await expect(page.locator('a[href^=\"ccswitch:\"]')).toHaveCount(0)
  await expect(page.getByRole('table')).toContainText('Local client')
  await expect(issued).toHaveCount(0)
  await page.getByRole('button', { name: 'Copy key: Local client' }).click()
  const options = page.getByRole('dialog', { name: 'Copy key' })
  await expect(options).toContainText('Only the digest and prefix')
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('fixture-only-secret')
  await options.getByRole('button', { name: 'Copy prefix only' }).click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('fixture-prefix')
  const exportName = 'Export to CC Switch'
  await page.getByRole('button', { name: exportName + ': Local client' }).click()
  const dialog = page.getByRole('dialog', { name: exportName })
  const input = dialog.getByLabel('API key')
  await input.fill('wrong')
  await expect(dialog.getByRole('alert')).toBeVisible()
  await input.fill('fixture-prefix-complete')
  await expect(dialog.getByRole('link')).toHaveAttribute('href', /apiKey=fixture-prefix-complete&/)
  await page.keyboard.press('Escape')
  await expect(page.locator('a[href^="ccswitch:"]')).toHaveCount(0)
  await page.route('**/api/v1/api-keys/fixture-key/rotate', (route) => route.fulfill({
    json: { key: created, secret: 'fixture-rotated-key', secret_disclosed: true, replayed: false },
  }))
  await page.setViewportSize({ width: 360, height: 740 })
  await page.getByRole('button', { name: 'Key actions: Local client' }).click()
  await page.getByRole('menuitem', { name: exportName }).click()
  await expect(input).toHaveValue('')
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Key actions: Local client' }).click()
  await page.getByRole('menuitem', { name: 'Rotate key' }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Rotate key' }).click()
  await expect(copy).toBeInViewport({ ratio: 1 })
  const rotatedImport = page.locator('a[href^=\"ccswitch:\"]').first()
  await expect(rotatedImport).toHaveAttribute('href', /fixture-rotated-key/)
  await copy.click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('fixture-rotated-key')
  await page.keyboard.press('Escape')
  await expect(issued).toHaveCount(0)
  await page.evaluate(() => navigator.clipboard.writeText('sentinel'))
  await fullCopy.click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('fixture-rotated-key')
  expect(await page.evaluate(() => JSON.stringify({ ...sessionStorage, ...localStorage }))).not.toContain('fixture-rotated-key')
})
