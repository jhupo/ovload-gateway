import { expect, test } from '../../web/node_modules/@playwright/test'
import { defaultAuditDraft } from '../../web/src/features/feature-settings/audit-draft'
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
    const apply = editor.getByRole('button', { name: 'Apply', exact: true })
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

test('persists an audit group and toggles a supplied judgment rule', async ({ page }) => {
  const rule = {
    id: 'input-rule', name: 'Input rule', enabled: false, flagThreshold: '70', hitThreshold: '90',
    instructions: 'Evaluate the sample.', trueCriteria: 'Matches the criterion.', falseCriteria: 'Does not match.',
  }
  const settings = await mockFeatureSettings(page, {
    ...defaultAuditDraft,
    prompt: { ...defaultAuditDraft.prompt, rules: [rule] },
  })
  await page.goto('/feature-settings')
  const scope = page.getByTestId('audit-scope')
  await scope.getByRole('button', { name: 'Add audit group', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('combobox').click()
  await page.getByRole('option', { name: 'OpenAI Standard', exact: true }).click()
  await dialog.getByRole('button', { name: 'Apply', exact: true }).click()
  await expect(scope.getByRole('table').getByText('OpenAI Standard', { exact: true })).toBeVisible()

  await expect(page.getByRole('button', { name: 'Add rule', exact: true })).toHaveCount(0)
  const rules = page.getByRole('table', { name: 'Judgment rules', exact: true })
  await expect(rules.getByRole('columnheader')).toHaveCount(5)
  await expect(rules.getByRole('button')).toHaveCount(0)
  await rules.getByRole('switch', { name: 'Enable rule Input rule', exact: true }).check()
  expect(settings.writes).toEqual([])
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  await save.click()
  await expect(save).toBeDisabled()
  const { audit } = settings.current().values
  expect(audit.shared.groupIds).toEqual([auditGroupId])
  expect(audit.prompt.rules).toEqual([{ ...rule, enabled: true }])
  expect(audit.content.rules).toEqual([])
})

for (const width of [390, 1280]) {
  test(`audit policy dialog keeps its size across tabs at ${width}px`, async ({ page }) => {
    await mockFeatureSettings(page)
    await page.setViewportSize({ width, height: 844 })
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await page.goto('/feature-settings')
    await page.getByRole('tab', { name: 'Security audit', exact: true }).click()
    await page.getByRole('button', { name: 'Handling policies', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: 'Handling policies', exact: true })
    const dimensions = () => dialog.evaluate(({ clientWidth, clientHeight }) => [clientWidth, clientHeight])
    const input = await dimensions()
    await dialog.getByRole('tab', { name: 'Output audit', exact: true }).click()
    await expect(dialog.getByRole('combobox', { name: 'Streaming output policy' })).toBeVisible()
    expect(await dimensions()).toEqual(input)
  })
}

test('validates the output policy on Apply and saves only editable audit settings', async ({ page }) => {
  const settings = await mockFeatureSettings(page)
  const initial = settings.current().values.audit
  await page.goto('/feature-settings')
  await page.getByRole('tab', { name: 'Security audit', exact: true }).click()
  const dialog = page.getByRole('dialog')
  const apply = dialog.getByRole('button', { name: 'Apply', exact: true })

  await page.getByRole('button', { name: 'Handling policies', exact: true }).click()
  for (const name of ['Basic audit settings', 'Automated actions', 'Blocking message settings']) {
    await expect(dialog.getByRole('heading', { name, exact: true })).toBeVisible()
  }
  await expect(dialog.getByRole('combobox', { name: 'Blocking HTTP status', exact: true })).toHaveCount(0)
  await dialog.getByRole('tab', { name: 'Output audit', exact: true }).click()
  const outputPanel = dialog.getByRole('tabpanel', { name: 'Output audit', exact: true })
  await expect(outputPanel.getByRole('heading', { name: 'Blocking and output delivery', exact: true })).toBeVisible()
  await expect(outputPanel.getByRole('combobox', { name: 'Blocking HTTP status', exact: true })).toHaveCount(0)
  await expect(outputPanel.getByLabel('Output buffer character limit', { exact: true })).toHaveCount(0)
  await outputPanel.getByLabel('Blocking message', { exact: true }).fill('Blocked by audit')
  const delivery = outputPanel.getByRole('combobox', { name: 'Streaming output policy' })
  const mode = outputPanel.getByRole('combobox', { name: 'Audit mode' })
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

  await expect(page.getByRole('button', { name: 'Detection settings', exact: true })).toHaveCount(0)
  await expect(page.getByRole('heading', { name: 'Detection settings', exact: true })).toBeVisible()
  await expect(page.getByLabel('Retry count', { exact: true })).toHaveCount(0)
  await expect(page.getByLabel('Sample rate (%)', { exact: true })).toHaveCount(0)
  await page.getByLabel('Blocked keywords (one per line)', { exact: true }).fill('fixture')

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
