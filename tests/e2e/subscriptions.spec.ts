import { test, expect } from '../../web/node_modules/@playwright/test'
import { parseCents, nextReset, newPlan, day, statusOf } from '../../web/src/features/subscriptions/data'
import type { CommercePage, Subscription } from '../../web/src/api/contracts/commerce'
import { mockWorkspaceSession } from './workspace-fixture'

type CommerceUser = CommercePage<'users'>['users'][number]

test('subscription money and reset boundaries', () => {
  expect(parseCents('29.01')).toBe(2901)
  for (const v of ['-1', '1.001', '1e2', '', 'NaN', '99999999']) expect(parseCents(v)).toBeNull()
  const now = Date.parse('2026-01-15T13:00:00Z')
  const row: Subscription = {
    id: 'fixture-subscription',
    displayId: 1,
    userId: 'fixture-user',
    plan: { ...newPlan(), timezone: 'Asia/Shanghai', resetTime: '09:00' },
    start: '2026-01-01T00:00:00Z',
    end: '2026-02-01T00:00:00Z',
    dailyUsed: 0,
    monthlyUsed: 0,
    revoked: false,
    notes: '',
  }
  const daily = nextReset(row, 'daily', now)
  expect(daily).toBe(Date.parse('2026-01-16T01:00:00Z'))
  expect(daily - now).toBeLessThanOrEqual(day)
  expect(nextReset(row, 'monthly', now)).toBe(Date.parse('2026-02-01T00:00:00Z'))
  expect(statusOf({ ...row, end: row.start }, now)).toBe('expired')
  expect(statusOf({ ...row, revoked: true }, now)).toBe('revoked')
})

const plan = {
  ...newPlan(),
  id: 'fixture-plan',
  revision: 1,
  name: 'Standard',
  priceCents: 1200,
  dailyCents: 500,
  weeklyCents: 1500,
  monthlyCents: 4000,
  published: true,
}
const user: CommerceUser = {
  id: 'fixture-user', username: 'Fixture customer', email: 'customer@example.invalid', status: 'active',
}
const row: Subscription = {
  id: 'fixture-subscription', displayId: 1, revision: 1, userId: user.id, plan,
  start: '2020-01-01T00:00:00Z', end: '2099-01-01T00:00:00Z',
  dailyUsed: 20, monthlyUsed: 100, revoked: false, notes: '',
}

test('publishing optimistically updates only the selected row and rolls back on error', async ({ page }) => {
  await mockWorkspaceSession(page, 'management', ['billing.read'])
  await page.setViewportSize({ width: 1440, height: 900 })
  const other = { ...plan, id: 'other-plan', name: 'Plus' }
  await page.route('**/api/admin/v1/commerce/plans?*', (route) => route.fulfill({
    json: { plans: [plan, other], records: [], users: [], total: 2 },
  }))
  let release!: () => void
  const response = new Promise<void>((resolve) => { release = resolve })
  await page.route('**/api/admin/v1/engagement', async (route) => {
    await response
    await route.fulfill({ status: 500, json: { error: { code: 'identity.unavailable' } } })
  })
  await page.goto('/orders/plans')
  const changes = page.getByRole('switch', { name: /Available for purchase Standard/ })
  const untouched = page.getByRole('switch', { name: /Available for purchase Plus/ })
  try {
    await expect(changes).toBeChecked()
    await changes.click()
    await expect(changes).not.toBeChecked()
    await expect(changes).toBeDisabled()
    await expect(untouched).toBeChecked()
    await expect(untouched).toBeEnabled()
  } finally {
    release()
  }
  await expect(changes).toBeChecked()
  await expect(changes).toBeEnabled()
})

for (const width of [1440, 390]) {
  test(`subscription command reads and refreshes its server page at ${width}px`, async ({ page }) => {
    await mockWorkspaceSession(page, 'management', ['billing.read'])
    await page.setViewportSize({ width, height: 900 })
    await page.emulateMedia({ colorScheme: width === 390 ? 'dark' : 'light', reducedMotion: 'reduce' })
    let record = row
    const writes: string[] = []
    await page.route('**/api/admin/v1/commerce/plans?*', (route) => route.fulfill({
      json: { plans: [plan], records: [], users: [], total: 1 },
    }))
    await page.route('**/api/admin/v1/commerce/subscriptions?*', (route) => {
      const term = new URL(route.request().url()).searchParams.get('search')?.toLowerCase() ?? ''
      const records = [user.username, plan.name].some((value) => value.toLowerCase().includes(term))
        ? [record]
        : []
      return route.fulfill({ json: { plans: [plan], records, users: [user], total: records.length } })
    })
    await page.route('**/api/admin/v1/engagement', (route) => {
      const request = route.request().postDataJSON()
      expect(request).toMatchObject({
        op: 'commerce',
        key: expect.stringMatching(/^[a-f0-9-]{36}$/),
        command: { action: 'revoke', id: row.id, revision: 1 },
      })
      writes.push(request.command.action)
      record = { ...record, revoked: true, revision: 2 }
      return route.fulfill({ json: {} })
    })
    await page.goto('/subscriptions')
    await expect(page.getByRole('heading', { name: 'Subscriptions', exact: true })).toBeVisible()
    const search = page.getByRole('textbox', { name: 'Search username / email' })
    await search.fill('unmatched')
    await expect(page.getByText('No results found.', { exact: true })).toBeVisible()
    await search.fill('Standard')
    const action = page.getByRole('button', { name: 'Actions for Fixture customer', exact: true })
    await action.click()
    await page.getByRole('menuitem', { name: 'Revoke subscription', exact: true }).click()
    const dialog = page.getByRole('alertdialog', { name: 'Revoke subscription', exact: true })
    await dialog.getByRole('button', { name: 'Confirm', exact: true }).click()
    await expect(dialog).toBeHidden()
    await expect(page.locator('[data-slot="badge"]').filter({ hasText: /^Revoked$/ }).filter({ visible: true })).toBeVisible()
    expect(writes).toEqual(['revoke'])
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
  })
}
