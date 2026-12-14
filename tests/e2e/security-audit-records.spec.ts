import { expect, test } from '../../web/node_modules/@playwright/test'
import type { AuditRecord } from '../../web/src/features/security-audit/data'
import { defaultAuditDraft } from '../../web/src/features/feature-settings/audit-draft'
import { defaultReferralDraft } from '../../web/src/features/feature-settings/referral-draft'
import { mockWorkspaceSession } from './workspace-fixture'

const records = Array.from({ length: 12 }, (_, index): AuditRecord => ({
  id: `audit-${String(index + 1).padStart(2, '0')}`,
  at: new Date(Date.UTC(2026, 0, index + 1)).toISOString(),
  stage: 'input',
  groupId: 'fixture-group',
  user: `Customer ${index + 1}`,
  email: `customer-${index + 1}@example.invalid`,
  keyName: 'Web app',
  endpoint: '/v1/chat/completions',
  model: 'fixture-model',
  result: 'flagged',
  action: 'recorded',
  latencyMs: 120,
  summary: 'Personal data [REDACTED]',
  content: 'Personal data [REDACTED]',
  risks: [{ category: 'pii', score: 0.7, threshold: 0.5 }],
}))

test.beforeEach(async ({ page }) => {
  await mockWorkspaceSession(page, 'management', ['security.settings.manage'])
  let current = [...records]
  await page.route('**/api/admin/v1/workspace/settings/features', (route) => route.fulfill({
    json: {
      revision: 1, updated_at: '2026-01-01T00:00:00Z', has_audit_secrets: {},
      values: { audit: defaultAuditDraft, referral: defaultReferralDraft },
    },
  }))
  await page.route('**/api/admin/v1/engagement/audit', (route) => route.fulfill({ json: current }))
  await page.route('**/api/admin/v1/engagement', (route) => {
    const body = route.request().postDataJSON()
    expect(body).toEqual({ op: 'delete_audit', ids: ['audit-01'] })
    current = current.filter((record) => !body.ids.includes(record.id))
    return route.fulfill({ json: {} })
  })
})

test('desktop audit table keeps sort semantics and restores focus after closing details', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/security-audit')
  const table = page.getByRole('table', { name: 'Audit records', exact: true })
  await expect(table.getByRole('columnheader')).toHaveText([
    'Time', 'User / Email / API Key', 'Endpoint / Model', 'Audited content', 'Result', 'Risk / Latency', 'Actions',
  ])
  const time = table.getByRole('columnheader', { name: 'Time' })
  const sort = time.getByRole('button', { name: 'Time' })
  await expect(time).toHaveAttribute('aria-sort', 'none')
  await sort.focus()
  await page.keyboard.press('Enter')
  await page.getByRole('menuitem', { name: 'Desc', exact: true }).click()
  await expect(time).toHaveAttribute('aria-sort', 'descending')
  await expect(sort).toBeFocused()
  const trigger = table.getByRole('button', { name: 'View audit-12', exact: true })
  await expect(table.locator('tbody tr').first()).toContainText('Customer 12')
  await trigger.click()
  const detail = page.getByRole('dialog')
  await expect(detail).toContainText('audit-12')
  await expect(detail.getByRole('table', { name: 'Risk assessment' })).toBeVisible()
  await expect(detail.getByRole('region', { name: 'Audited content' }).locator('pre')).toContainText('[REDACTED]')
  await page.keyboard.press('Escape')
  await expect(detail).toBeHidden()
  await expect(trigger).toBeFocused()
  await page.getByRole('button', { name: 'Next page', exact: true }).click()
  await expect(table.getByRole('button', { name: 'View audit-01', exact: true })).toBeVisible()
})

test('filtered and deleted records use the shared table state', async ({ page }) => {
  await page.goto('/security-audit')
  const search = page.getByPlaceholder('Search prompt, user, email or key name')
  await search.fill('no-matching-record')
  await expect(page.getByText('No results found.', { exact: true }).filter({ visible: true })).toBeVisible()
  await search.fill('customer-1@example.invalid')
  const trigger = page.getByRole('button', { name: 'Delete audit-01', exact: true })
  await trigger.click()
  const confirmation = page.getByRole('alertdialog')
  await confirmation.getByRole('button', { name: 'Cancel', exact: true }).click()
  await expect(trigger).toBeFocused()
  await trigger.click()
  await confirmation.getByRole('button', { name: 'Delete', exact: true }).click()
  await expect(trigger).toHaveCount(0)
  await expect(search).toBeFocused()
  await page.reload()
  await expect(page.getByRole('button', { name: 'View audit-02', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'View audit-01', exact: true })).toHaveCount(0)
})

test('compact audit rows and details fit a 320 px dark viewport', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 844 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
  await page.goto('/security-audit')
  await expect(page.getByRole('heading', { name: 'Security Audit', exact: true })).toBeVisible()
  await expect(page.getByRole('table', { name: 'Audit records', exact: true })).toBeHidden()
  const trigger = page.getByRole('list', { name: 'Audit records' }).getByRole('button', { name: 'View audit-01', exact: true })
  await expect(trigger).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320)
  await trigger.click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('audit-01')
  expect(await dialog.evaluate((element) => element.scrollWidth)).toBeLessThanOrEqual((await dialog.boundingBox())!.width)
  await page.keyboard.press('Escape')
  await expect(trigger).toBeFocused()
})
