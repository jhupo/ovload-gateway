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
    const matches = records.filter(({ id, plan, revoked }) =>
      (status === 'current' ? !revoked : revoked) && (id.includes(search) || plan.name.includes(search))
    )
    const result: CommercePage<'records'> = { records: matches, total: matches.length }
    return route.fulfill({ json: result })
  })
  return queries
}

test('subscriptions display owned quotas and request history with server filters', async ({ page }) => {
  const queries = await mockSubscriptions(page)
  await page.goto('/user/subscriptions')
  await expect(page.getByRole('dialog', { name: 'My subscriptions', exact: true })).toBeVisible()
  await expect(page.getByTestId('owned-subscription')).toHaveCount(2)
  const pro = page.getByTestId('owned-subscription').filter({ hasText: 'subscription-pro' })
  await expect(pro).toContainText('Unlimited')
  await expect(pro.getByRole('progressbar', { name: 'Pro · Daily quota', exact: true })).toHaveAttribute('aria-valuenow', '15')
  const trigger = pro.getByRole('button', { name: 'Subscription details · subscription-pro', exact: true })
  await trigger.click()
  const dialog = page.getByRole('dialog', { name: 'Subscription details', exact: true })
  await expect(dialog).toContainText('#1')
  await expect(dialog).toContainText('$59.00')
  await page.keyboard.press('Escape')
  await expect(trigger).toBeFocused()
  await page.getByRole('tab', { name: 'Subscription history', exact: true }).click()
  const table = page.getByRole('table', { name: 'Subscription history', exact: true })
  await expect(table).toContainText('Former plan')
  await expect(table).toContainText('#3')
  await expect(table).toContainText('Terminated')
  await page.getByRole('textbox', { name: 'Search plan or subscription ID…' }).fill('missing-plan')
  await expect(page.getByText('No results found.', { exact: true }).filter({ visible: true })).toBeVisible()
  expect(queries[0]?.get('status')).toBe('current')
  expect(queries.at(-1)?.get('status')).toBe('history')
  expect(queries.at(-1)?.get('search')).toBe('missing-plan')
})

test('mobile keeps subscription cards and historical details within the billing content', async ({ page }) => {
  await mockSubscriptions(page)
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/user/subscriptions')
  await expect(page.getByRole('dialog', { name: 'My subscriptions', exact: true })).toBeVisible()
  await expect(page.getByTestId('owned-subscription')).toHaveCount(2)
  expect(await page.getByTestId('owned-subscription').evaluateAll((cards) =>
    cards.every((card) => card.scrollWidth <= card.clientWidth)
  )).toBe(true)
  await page.getByRole('tab', { name: 'Subscription history', exact: true }).click()
  const details = page.getByRole('button', { name: 'Subscription details · subscription-ended', exact: true })
  await details.click()
  const dialog = page.getByRole('dialog', { name: 'Subscription details', exact: true })
  await expect(dialog).toContainText('Terminated')
  await dialog.locator('[data-slot=dialog-footer]').getByRole('button', { name: 'Close', exact: true }).click()
  await expect(details).toBeFocused()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})
