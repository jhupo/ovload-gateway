import { expect, type Page } from '../../web/node_modules/@playwright/test'
import type { GatewaySettingsSnapshot } from '../../web/src/api/gateway-settings'
import { mockSettings, platform } from './settings-api-fixture'

export async function mockGatewaySettings(page: Page) {
  await mockSettings(page)
  let saved: GatewaySettingsSnapshot = {
    configRevision: 17,
    codexPrivacyPolicy: { enabled: false, onError: 'skip_rule', rules: [] },
    requestLocationEnabled: false,
    requestLocation: { country: 'US', region: 'Fixture', city: 'Fixture', timezone: 'UTC' },
    refreshMarginSeconds: 300, refreshConcurrency: 2,
    maxConcurrentPerAccount: 0, maxWaitingPerKey: 0, maxWaitingPerAccount: 0,
    concurrencyWaitTimeoutSeconds: 30, openaiGuardianReservedConcurrency: 1,
    openaiAccountAffinity: 'strict', openaiAffinityConcurrencyWaitSeconds: 3,
    maxAccountRotations: 3, openaiSessionAffinityTtlHours: 24,
    retryableHttpStatuses: [],
    responsesMaxDecompressedBodyBytes: 67_108_864,
    minCodexDesktopVersion: null, minCodexCliVersion: null,
    smartScheduling: { loadWeight: 1, quotaWeight: 0.8, healthWeight: 1, latencyWeight: 0.5, resetWeight: 0, queueWeight: 0 },
    usageRetentionDays: 7, opsEventRetentionDays: 30, auditRetentionDays: 90,
    accountAutoFreezeEnabled: false, accountAutoFreezeThreshold: 3,
    accountAutoFreezeWindowSeconds: 300, accountAutoFreezeDurationSeconds: 600,
    accountAutoFreezeProbeEnabled: false, accountAutoFreezeProbeModel: null,
    accountAutoFreezeAdaptiveConcurrency: false,
    accountWarmupEnabled: false, accountWarmupScheduleTime: '08:00', accountWarmupModel: null,
    resetCreditLeadMinutes: 60, resetCreditMaxWeeklyRemainingPercent: null,
    modelMappings: { 'fixture-model': 'fixture-upstream' }, providerRequestProfiles: {}, rotationStrategy: 'smart',
  }
  const writes: unknown[] = []
  let conflict = false
  let loseResponse = false
  let failRead = false
  await page.route('**/api/admin/settings', (route) =>
    failRead ? route.abort() : platform(route, saved)
  )
  await page.route('**/api/admin/settings/update', (route) => {
    expect(route.request().method()).toBe('POST')
    expect(route.request().headers()['x-csrf-token']).toBe('fixture-csrf')
    const payload: unknown = route.request().postDataJSON()
    writes.push(payload)
    if (conflict) return route.fulfill({ status: 409, json: { code: 409, message: 'Revision conflict' } })
    expect(payload).toMatchObject({ configRevision: saved.configRevision })
    if (!payload || typeof payload !== 'object') throw new Error('Invalid gateway settings')
    saved = { ...saved, ...payload, configRevision: saved.configRevision + 1 }
    if (loseResponse) return route.abort()
    return platform(route, saved)
  })
  return {
    current: () => saved,
    writes,
    setConflict: (value: boolean) => {
      conflict = value
      if (value) saved = { ...saved, configRevision: saved.configRevision + 1, opsEventRetentionDays: 31 }
    },
    setLoseResponse: (value: boolean) => { loseResponse = value },
    setFailRead: (value: boolean) => { failRead = value },
  }
}
