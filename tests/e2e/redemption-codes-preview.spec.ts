import { expect, test } from '../../web/node_modules/@playwright/test'
import type { RedemptionCode } from '../../web/src/api/contracts/commerce'
import { mockSettings, updatedAt } from './settings-api-fixture'

test('validates batch limits and lists, exports and reloads generated codes from the API', async ({ page }) => {
  await mockSettings(page, ['billing.read', 'billing.manage'])
  const commands: unknown[] = []
  const codes: RedemptionCode[] = []
  await page.route('**/api/admin/v1/commerce/codes?*', (route) => {
    const url = new URL(route.request().url())
    const search = url.searchParams.get('search') ?? ''
    const matches = codes.filter((code) => code.code.includes(search) || code.notes.includes(search))
    return route.fulfill({ json: { codes: matches, page: 1, size: 10, total: matches.length } })
  })
  await page.route('**/api/admin/v1/engagement/commerce-plans', (route) => route.fulfill({ json: { plans: [] } }))
  await page.route('**/api/admin/v1/engagement', (route) => {
    const command: unknown = route.request().postDataJSON()
    commands.push(command)
    for (const index of [1, 2]) codes.push({
      id: String(index), code: 'BATCH-' + index, type: 'balance', value: 5000, planName: '', maxUses: 10,
      perUser: 2, used: 0, expiresAt: null, disabled: false, notes: 'Fixture batch',
      createdAt: updatedAt, history: [],
    })
    return route.fulfill({ json: { codes } })
  })
  await page.goto('/redemption-codes')
  await page.getByRole('button', { name: 'Generate codes', exact: true }).click()
  const dialog = page.getByRole('dialog')
  const generate = dialog.getByRole('button', { name: 'Generate codes', exact: true })
  const quantity = dialog.getByLabel('Quantity (1–100)', { exact: true })
  await quantity.fill('101')
  await generate.click()
  await expect(quantity).toHaveAttribute('aria-invalid', 'true')
  expect(commands).toHaveLength(0)
  await quantity.fill('2')
  await dialog.getByLabel('Total uses per code', { exact: true }).fill('10')
  await dialog.getByLabel('Uses per user', { exact: true }).fill('2')
  await dialog.getByLabel('Notes', { exact: true }).fill('Fixture batch')
  await generate.click()
  await expect(dialog).toBeHidden()
  expect(commands[0]).toMatchObject({
    op: 'commerce', key: expect.any(String),
    command: { action: 'generate', count: 2, max_uses: 10, per_user: 2, notes: 'Fixture batch' },
  })
  const search = page.getByRole('textbox', { name: 'Search code, notes, user email' })
  await search.fill('BATCH-2')
  await expect(page.getByText('BATCH-2', { exact: true }).filter({ visible: true })).toBeVisible()
  await expect(page.getByText('BATCH-1', { exact: true }).filter({ visible: true })).toHaveCount(0)
  const exported = page.waitForEvent('download')
  await page.getByRole('button', { name: 'Export', exact: true }).click()
  expect((await exported).suggestedFilename()).toBe('redemption-codes.csv')
  await page.reload()
  await expect(page.getByText('BATCH-2', { exact: true }).filter({ visible: true })).toBeVisible()
})
