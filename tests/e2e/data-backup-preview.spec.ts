import { expect, test } from '../../web/node_modules/@playwright/test'
import type { BackupRecord, BackupSettings } from '../../web/src/api/backups'
import { mockSettings, platform, updatedAt } from './settings-api-fixture'

test('edits scheduled backups independently and loads records from the server', async ({ page }) => {
  await mockSettings(page)
  let settings: BackupSettings = {
    storageEnabled: true, scheduleTimezone: 'UTC', storageRevision: 1,
    endpoint: 'https://backups.example.com', region: 'us-east-1', bucket: 'fixture-backups',
    prefix: '', forcePathStyle: false, verified: true, hasAccessKey: true, hasSecret: true,
    scheduleEnabled: false, cronExpression: '0 2 * * *', retentionDays: 14, retentionCount: 10,
    nextRunAt: null, lastVerifiedAt: null, updatedAt,
  }
  const record: BackupRecord = {
    id: 'fixture-record', triggerKind: 'scheduled', status: 'completed', objectKey: 'ovload_fixture.sql.gz',
    sizeBytes: 1024, sha256: null, attemptCount: 1, errorCode: null, errorMessage: null,
    startedAt: updatedAt, completedAt: updatedAt, expiresAt: null, createdAt: updatedAt, updatedAt,
  }
  const writes: unknown[] = []
  await page.route('**/api/admin/settings/backups', (route) => platform(route, settings))
  await page.route('**/api/admin/settings/backups/images', (route) => platform(route, {
    enabled: false, endpoint: '', region: '', bucket: '', prefix: '', publicDomain: '',
    presignedExpiryHours: 24, forcePathStyle: false, hasAccessKey: false, hasSecret: false, verified: false,
  }))
  await page.route('**/api/admin/settings/backups/records?*', (route) => platform(route, {
    items: [record], page: { page: 1, pageSize: 10, total: 1, totalPages: 1 },
  }))
  await page.route('**/api/admin/settings/backups/schedule/update', (route) => {
    expect(route.request().headers()['x-csrf-token']).toBe('fixture-csrf')
    const payload: unknown = route.request().postDataJSON()
    writes.push(payload)
    if (!payload || typeof payload !== 'object') throw new Error('Invalid schedule')
    settings = { ...settings, ...payload }
    return platform(route, settings)
  })
  await page.goto('/data-backup')
  await expect(page.getByRole('switch', { name: 'Enable S3 storage', exact: true })).toBeChecked()
  const schedule = page.getByRole('tab', { name: 'Schedule', exact: true })
  await schedule.click()
  const enable = page.getByRole('switch', { name: 'Enable scheduled backup', exact: true })
  await enable.check()
  await page.getByLabel('Maximum retained copies', { exact: true }).fill('0')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled()
  expect(writes).toEqual([{ scheduleEnabled: true, cronExpression: '0 2 * * *', retentionDays: 14, retentionCount: 0 }])
  await expect(page.getByRole('table', { name: 'Backup records', exact: true })).toContainText('ovload_fixture.sql.gz')
  await page.reload()
  await schedule.click()
  await expect(enable).toBeChecked()
})

for (const width of [390, 1440]) {
  test(`direct backup download works without S3 at ${width}px`, async ({ page }) => {
    await mockSettings(page)
    await page.setViewportSize({ width, height: 820 })
    await page.route('**/api/admin/settings/backups', (route) => platform(route, {
      storageEnabled: false, scheduleTimezone: 'Asia/Shanghai', storageRevision: 1,
      endpoint: null, region: null, bucket: null, prefix: null, forcePathStyle: false,
      verified: false, hasAccessKey: false, hasSecret: false, scheduleEnabled: false,
      cronExpression: null, retentionDays: 0, retentionCount: 0, nextRunAt: null,
      lastVerifiedAt: null, updatedAt,
    } satisfies BackupSettings))
    await page.route('**/api/admin/settings/backups/images', (route) => platform(route, {
      enabled: false, endpoint: '', region: '', bucket: '', prefix: '', publicDomain: '',
      presignedExpiryHours: 24, forcePathStyle: false, hasAccessKey: false, hasSecret: false, verified: false,
    }))
    const archive = Buffer.from('1f8b080000000000000303000000000000000000', 'hex')
    await page.route('**/api/admin/settings/backups/export', (route) => {
      expect(route.request().method()).toBe('POST')
      expect(route.request().headers()['x-csrf-token']).toBe('fixture-csrf')
      return route.fulfill({ contentType: 'application/gzip', body: archive })
    })
    await page.goto('/data-backup')
    await expect(page.getByRole('switch', { name: 'Enable S3 storage' })).toBeDisabled()
    await expect(page.locator('#backup-prefix')).toHaveValue('ovload')
    const download = page.waitForEvent('download')
    await page.getByRole('button', { name: 'Download backup' }).click()
    const file = await download
    expect(file.suggestedFilename()).toMatch(/^ovload-.*\.sql\.gz$/)
    const chunks = []
    for await (const chunk of await file.createReadStream()) chunks.push(chunk)
    expect(Buffer.concat(chunks)).toEqual(archive)
    await expect(page.getByRole('button', { name: 'Download backup' })).toBeEnabled()
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
  })
}
