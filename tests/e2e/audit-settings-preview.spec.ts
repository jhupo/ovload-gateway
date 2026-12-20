import { expect, test } from '../../web/node_modules/@playwright/test'
import { auditGroupId, mockFeatureSettings } from './settings-api-fixture'

test('validates audit nodes and saves ordered public configuration with separate credentials', async ({ page }) => {
  const settings = await mockFeatureSettings(page)
  const secret = 'fixture-audit-api-key'
  await page.goto('/feature-settings')
  const tab = page.getByRole('tab', { name: 'Security audit', exact: true })
  await tab.click()
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  for (const name of ['Guard A', 'Guard B']) {
    await page.getByRole('button', { name: 'Add node', exact: true }).click()
    const editor = page.getByRole('dialog')
    const apply = editor.getByRole('button', { name: 'Apply to draft', exact: true })
    await expect(editor.getByLabel('Timeout (ms)', { exact: true })).toHaveCount(0)
    await expect(editor.getByLabel('State character limit', { exact: true })).toHaveCount(0)
    await editor.getByLabel('Node name', { exact: true }).fill(name)
    const url = editor.getByLabel('Base URL', { exact: true })
    await url.fill('ftp://audit.example.com')
    await editor.getByLabel('Model', { exact: true }).fill('jev-1.13.0')
    await apply.click()
    await expect(url).toHaveAttribute('aria-invalid', 'true')
    await url.fill('https://audit.example.com')
    if (name === 'Guard A') await editor.getByLabel('API Key', { exact: true }).fill(secret)
    await apply.click()
    await expect(editor).toBeHidden()
  }
  await page.getByRole('button', { name: 'Move up Guard B', exact: true }).click()
  settings.fail(true)
  await save.click()
  await expect(page.getByRole('button', { name: 'Retry', exact: true }).filter({ visible: true }).first()).toBeVisible()
  expect(settings.current().revision).toBe(1)
  settings.fail(false)
  await save.click()
  await expect(save).toBeDisabled()
  expect(settings.current().values.audit.shared.endpoints).toEqual([
    expect.objectContaining({ name: 'Guard B' }),
    expect.objectContaining({ name: 'Guard A' }),
  ])
  for (const node of settings.current().values.audit.shared.endpoints) {
    expect(node).not.toHaveProperty('timeoutMs')
    expect(node).not.toHaveProperty('stateCharLimit')
  }
  expect(JSON.stringify(settings.current())).not.toContain(secret)
  expect(settings.writes[1]).toMatchObject({ credentials_revision: 1, audit_secrets: expect.any(Object) })
  expect(JSON.stringify(settings.writes[1])).toContain(secret)
  await page.reload()
  await tab.click()
  await expect(page.getByRole('switch', { name: 'Enable node Guard B', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Edit node Guard A', exact: true }).click()
  const editor = page.getByRole('dialog')
  const key = editor.getByLabel('API Key', { exact: true })
  await expect(key).toHaveAttribute('placeholder', /\S/)
  await editor.getByRole('button', { name: 'Clear saved key', exact: true }).click()
  await expect(key).toHaveAttribute('placeholder', '')
})

test('persists a group selection and validates judgment thresholds before saving', async ({ page }) => {
  const settings = await mockFeatureSettings(page)
  await page.goto('/feature-settings')
  const scope = page.getByTestId('audit-scope')
  await scope.getByRole('button', { name: 'Add audit group', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('combobox').click()
  await page.getByRole('option', { name: 'OpenAI Standard', exact: true }).click()
  await dialog.getByRole('button', { name: 'Add to draft', exact: true }).click()
  await expect(scope.getByRole('table').getByText('OpenAI Standard', { exact: true })).toBeVisible()

  await page.getByRole('button', { name: 'Add rule', exact: true }).click()
  await dialog.getByLabel('Rule name', { exact: true }).fill('Input rule')
  await dialog.getByLabel('Judgment instructions', { exact: true }).fill('Evaluate the sample.')
  await dialog.getByLabel('True criterion (risk present)', { exact: true }).fill('The sample meets the criterion.')
  await dialog.getByLabel('False criterion (risk absent)', { exact: true }).fill('The sample falls outside the criterion.')
  await dialog.getByLabel('Flag probability (%)', { exact: true }).fill('70')
  const hit = dialog.getByLabel('Hit probability (%)', { exact: true })
  await hit.fill('35')
  const apply = dialog.getByRole('button', { name: 'Apply to draft', exact: true })
  await apply.click()
  await expect(hit).toHaveAttribute('aria-invalid', 'true')
  expect(settings.writes).toEqual([])
  await hit.fill('90')
  await apply.click()
  await expect(dialog).toBeHidden()
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  await save.click()
  await expect(save).toBeDisabled()
  const { audit } = settings.current().values
  expect(audit.shared.groupIds).toEqual([auditGroupId])
  expect(audit.prompt.rules).toEqual([
    expect.objectContaining({ name: 'Input rule', flagThreshold: '70', hitThreshold: '90' }),
  ])
  expect(audit.content.rules).toEqual([])
})

test('validates the output policy on Apply and saves only editable audit settings', async ({ page }) => {
  const settings = await mockFeatureSettings(page)
  const initial = settings.current().values.audit
  await page.goto('/feature-settings')
  await page.getByRole('tab', { name: 'Security audit', exact: true }).click()
  const dialog = page.getByRole('dialog')
  const apply = dialog.getByRole('button', { name: 'Apply to draft', exact: true })

  await page.getByRole('button', { name: 'Handling policies', exact: true }).click()
  for (const name of ['Basic audit settings', 'Automated actions', 'Blocking message settings']) {
    await expect(dialog.getByRole('heading', { name, exact: true })).toBeVisible()
  }
  await expect(dialog.getByRole('combobox', { name: 'Blocking HTTP status', exact: true })).toHaveCount(0)
  await dialog.getByRole('tab', { name: 'Output audit', exact: true }).click()
  await expect(dialog.getByRole('heading', { name: 'Blocking and output delivery', exact: true })).toBeVisible()
  await expect(dialog.getByRole('combobox', { name: 'Blocking HTTP status', exact: true })).toHaveCount(0)
  await expect(dialog.getByLabel('Output buffer character limit', { exact: true })).toHaveCount(0)
  await dialog.getByLabel('Blocking message', { exact: true }).fill('Blocked by audit')
  const delivery = dialog.getByRole('combobox', { name: 'Streaming output policy' })
  const mode = dialog.getByRole('combobox', { name: 'Audit mode' })
  await delivery.click()
  await page.getByRole('option', { name: 'Release then record (observe only)', exact: true }).click()
  await mode.click()
  await page.getByRole('option', { name: 'Block', exact: true }).click()
  await apply.click()
  await expect(delivery).toHaveAttribute('aria-invalid', 'true')
  await mode.click()
  await page.getByRole('option', { name: 'Observe only', exact: true }).click()
  await apply.click()
  await expect(dialog).toBeHidden()

  await page.getByRole('button', { name: 'Detection settings', exact: true }).click()
  await expect(dialog.getByRole('heading', { name: 'Keyword rules', exact: true })).toBeVisible()
  await expect(dialog.getByLabel('Retry count', { exact: true })).toHaveCount(0)
  await expect(dialog.getByLabel('Sample rate (%)', { exact: true })).toHaveCount(0)
  await dialog.getByLabel('Blocked keywords (one per line)', { exact: true }).fill('fixture')
  await apply.click()

  await page.getByRole('button', { name: 'Record retention', exact: true }).click()
  await expect(dialog.getByRole('heading', { name: 'Data retention settings', exact: true })).toBeVisible()
  await expect(dialog.getByLabel('Non-matching records (days, max 3)', { exact: true })).toHaveCount(0)
  await dialog.getByLabel('Risk records (days)', { exact: true }).fill('45')
  await apply.click()

  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  await save.click()
  await expect.poll(() => settings.current().revision).toBe(2)
  await expect(save).toBeDisabled()
  expect(settings.current().values.audit).toEqual({
    ...initial,
    content: {
      ...initial.content,
      delivery: 'observe',
      blockMessage: 'Blocked by audit',
    },
    shared: {
      ...initial.shared,
      keywords: 'fixture',
      hitRetentionDays: '45',
    },
  })
})
