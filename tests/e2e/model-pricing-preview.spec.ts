import { expect, test } from '../../web/node_modules/@playwright/test'
import type { ProcurementCatalog } from '../../web/src/api/procurement-pricing'
import { mockGatewaySettings } from './gateway-settings-api-fixture'
import { platform } from './settings-api-fixture'

test('edits an exact model price directly through the price catalog endpoint', async ({ page }) => {
  const runtime = await mockGatewaySettings(page)
  const catalog: ProcurementCatalog = {
    defaults: { openai: { 'fixture-model': { multiplierBps: 10000, bands: { standard: { input: '1', output: '2', cacheRead: '0.5', cacheWrite: '0' } } } } },
    synced: {}, overrides: {}, syncedAt: null, syncedAtDisplay: null,
  }
  const writes: unknown[] = []
  await page.route('**/api/admin/settings/pricing', (route) => platform(route, catalog))
  await page.route('**/api/admin/settings/pricing/update', (route) => {
    const payload: unknown = route.request().postDataJSON()
    writes.push(payload)
    catalog.overrides = { openai: { 'fixture-model': { multiplierBps: 10000, bands: { standard: { input: '1.25', output: '2', cacheRead: '0.5', cacheWrite: '0' } } } } }
    return platform(route, { saved: true })
  })
  await page.goto('/gateway-settings')
  const pricing = page.getByRole('tab', { name: 'Model pricing', exact: true })
  await pricing.click()
  await page.getByRole('button', { name: 'Edit price fixture-model', exact: true }).click()
  const editor = page.getByRole('dialog')
  const input = editor.getByLabel('Input', { exact: true })
  const save = editor.getByRole('button', { name: 'Save Prices', exact: true })
  await input.fill('0.00001')
  await save.click()
  await expect(input).toHaveAttribute('aria-invalid', 'true')
  expect(writes).toEqual([])
  await input.fill('0001.2500')
  await save.click()
  await expect(editor).toBeHidden()
  expect(writes[0]).toMatchObject({
    provider: 'openai', models: ['fixture-model'],
    change: { action: 'replace', pricing: { bands: { standard: { input: '1.25' } } } },
  })
  expect(runtime.writes).toEqual([])
  await page.reload()
  await pricing.click()
  await page.getByRole('button', { name: 'Edit price fixture-model', exact: true }).click()
  await expect(input).toHaveValue('1.25')
})
