import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import type { CommercePage, Subscription } from '../../web/src/api/contracts/commerce'
import { newPlan } from '../../web/src/features/subscriptions/data'
import { mockWorkspaceSession } from './workspace-fixture'

const records: Subscription[] = [
  { id: 'subscription-pro', name: 'Pro', end: '2027-01-15T00:00:00Z', used: 300, revoked: false },
  { id: 'subscription-dev', name: 'Gemini Dev', end: '2027-03-15T00:00:00Z', used: 1700, revoked: false },
  { id: 'subscription-ended', name: 'Former plan', end: '2026-10-15T00:00:00Z', used: 300, revoked: true },
].map(({ id, name, end, used, revoked }, index) => ({
  id,
  displayId: index + 1,
  userId: 'fixture-user',
  plan: {
    ...newPlan(),
    id: `plan-${id}`,
    name,
    priceCents: 5900,
    dailyCents: 2000,
    monthlyCents: 20000,
    unlimited: { daily: false, weekly: true, monthly: false },
  },
  start: '2026-01-01T00:00:00Z',
  end,
  dailyUsed: used,
  monthlyUsed: used,
  revoked,
  notes: '',
}))

async function mockSubscriptions(page: Page) {
  await mockWorkspaceSession(page, 'customer')
  await page.clock.setFixedTime(new Date('2026-12-10T18:00:00Z'))
  await page.emulateMedia({ reducedMotion: 'reduce' })
  const queries: URLSearchParams[] = []
  await page.route('**/api/v1/commerce/records?*', (route) => {
    const params = new URL(route.request().url()).searchParams
    queries.push(params)
    const search = params.get('search') ?? ''
    const status = params.get('status')
    const matches = records.filter(({ displayId, plan, revoked }) =>
      (!status || status === 'all' || status.split(',').includes(revoked ? 'revoked' : 'active')) &&
      (String(displayId) === search.replace(/^#/, '') || plan.name.includes(search))
    )
    const result: CommercePage<'records'> = { records: matches, total: matches.length }
    return route.fulfill({ json: result })
  })
  return queries
}

test('subscriptions display owned quotas and request filtered records from the server', async ({ page }) => {
  const queries = await mockSubscriptions(page)
  await page.goto('/user/subscriptions')
  await expect(page.getByRole('dialog', { name: 'My subscriptions', exact: true })).toBeVisible()
  const table = page.getByRole('table', { name: 'My subscriptions', exact: true })
  await expect(table.locator('tbody tr')).toHaveCount(3)
  const trigger = table.getByRole('button', { name: 'Subscription details · #1', exact: true })
  await trigger.click()
  const dialog = page.getByRole('dialog', { name: 'Subscription details', exact: true })
  await expect(dialog).toContainText('#1')
  await expect(dialog).toContainText('$59.00')
  await expect(dialog).toContainText('Unlimited')
  await page.keyboard.press('Escape')
  await expect(trigger).toBeFocused()
  await expect(table).toContainText('Former plan')
  await expect(table).toContainText('#3')
  await expect(table).toContainText('Terminated')
  await page.getByRole('textbox', { name: 'Search plan or subscription ID…' }).fill('missing-plan')
  await expect(page.getByText('No results found.', { exact: true }).filter({ visible: true })).toBeVisible()
  expect(queries[0]?.get('status')).toBe('all')
  expect(queries.at(-1)?.get('search')).toBe('missing-plan')
})

test('mobile keeps subscription cards and historical details within the billing content', async ({ page }) => {
  await mockSubscriptions(page)
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/user/subscriptions')
  await expect(page.getByRole('dialog', { name: 'My subscriptions', exact: true })).toBeVisible()
  const cards = page.getByRole('list', { name: 'My subscriptions', exact: true }).getByRole('listitem')
  await expect(cards).toHaveCount(3)
  expect(await cards.evaluateAll((cards) =>
    cards.every((card) => card.scrollWidth <= card.clientWidth)
  )).toBe(true)
  const former = cards.filter({ hasText: 'Former plan' })
  await expect(former.getByText('#3', { exact: true })).toBeVisible()
  const details = former.getByRole('button', { name: 'Subscription details · #3', exact: true })
  await details.click()
  const dialog = page.getByRole('dialog', { name: 'Subscription details', exact: true })
  await expect(dialog).toContainText('Terminated')
  await dialog.locator('[data-slot=dialog-footer]').getByRole('button', { name: 'Close', exact: true }).click()
  await expect(details).toBeFocused()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})
