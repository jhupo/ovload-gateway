import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockGatewaySettings } from './gateway-settings-api-fixture'

test('validates usage retention, saves the loaded revision, and restores settings after reload', async ({ page }) => {
  const settings = await mockGatewaySettings(page)
  await page.goto('/gateway-settings')
  const retention = page.getByRole('spinbutton', { name: 'Request records · days', exact: true })
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  const {
    refreshMarginSeconds, refreshConcurrency, maxAccountRotations, openaiAffinityConcurrencyWaitSeconds,
    smartScheduling, opsEventRetentionDays, auditRetentionDays, accountAutoFreezeThreshold,
    accountAutoFreezeWindowSeconds, accountAutoFreezeDurationSeconds, accountAutoFreezeProbeEnabled,
    accountAutoFreezeAdaptiveConcurrency, accountAutoFreezeProbeModel,
  } = settings.current()
  await expect(retention).toHaveValue('7')
  await expect(page.locator('#gateway-settings-form').getByRole('spinbutton')).toHaveCount(1)
  await expect(save).toBeDisabled()
  await retention.fill('366')
  await save.click()
  await expect(retention).toHaveAttribute('aria-invalid', 'true')
  expect(settings.writes).toEqual([])
  await retention.fill('30')
  await save.click()
  await expect.poll(() => settings.current().configRevision).toBe(18)
  await expect(save).toBeDisabled()
  expect(settings.writes[0]).toMatchObject({
    configRevision: 17, usageRetentionDays: 30,
    refreshMarginSeconds, refreshConcurrency, maxAccountRotations, openaiAffinityConcurrencyWaitSeconds,
    smartScheduling, opsEventRetentionDays, auditRetentionDays, accountAutoFreezeThreshold,
    accountAutoFreezeWindowSeconds, accountAutoFreezeDurationSeconds, accountAutoFreezeProbeEnabled,
    accountAutoFreezeAdaptiveConcurrency, accountAutoFreezeProbeModel,
  })
  expect(settings.writes[0]).not.toHaveProperty('providerRequestProfiles')
  await page.reload()
  await expect(retention).toHaveValue('30')
})

test('keeps a conflicting draft visible and requires explicit review of the new revision', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const settings = await mockGatewaySettings(page)
  await page.goto('/gateway-settings')
  const retention = page.getByRole('spinbutton', { name: 'Request records · days', exact: true })
  await retention.fill('35')
  settings.setConflict(true)
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  await save.click()
  await expect(page.getByText('Server settings are at revision 18.', { exact: false })).toBeVisible()
  await expect(save).toBeDisabled()
  await expect(retention).toHaveValue('35')
  expect(settings.current().usageRetentionDays).toBe(7)
  settings.setConflict(false)
  await page.getByRole('button', { name: 'Review my changes' }).click()
  await expect(retention).toHaveValue('35')
  await save.click()
  await expect(save).toBeDisabled()
  expect(settings.writes[1]).toMatchObject({ configRevision: 18, usageRetentionDays: 35, opsEventRetentionDays: 31 })
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
})

test('reconciles a committed save after both its response and first read are lost', async ({ page }) => {
  const settings = await mockGatewaySettings(page)
  await page.goto('/gateway-settings')
  const retention = page.getByRole('spinbutton', { name: 'Request records · days', exact: true })
  const save = page.getByRole('button', { name: 'Save', exact: true }).filter({ visible: true })
  await expect(retention).toHaveValue('7')
  settings.setLoseResponse(true)
  settings.setFailRead(true)
  await retention.fill('21')
  await save.click()
  const verify = page.getByRole('button', { name: 'Check server settings' })
  await expect(verify).toBeEnabled()
  await expect(save).toBeDisabled()
  await expect(retention).toHaveValue('21')
  expect(settings.current().usageRetentionDays).toBe(21)
  settings.setFailRead(false)
  await verify.click()
  await expect(verify).toHaveCount(0)
  await expect(retention).toBeEnabled()
  await expect(save).toBeDisabled()
  expect(settings.writes).toHaveLength(1)
})
