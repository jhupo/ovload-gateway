import { afterEach, expect, test, vi } from 'vitest'
import {
  gatewaySettingsApi,
  gatewaySettingsSchema,
  type GatewaySettingsSnapshot,
} from '@/api/gateway-settings'
import { PlatformPreflightError } from '@/api/platform-client'
import { useIdentitySession } from '@/stores/identity-session'
import { ensureStepUp } from '@/api/step-up'
import {
  gatewayDraft,
  gatewayErrors,
  gatewayReplacement,
  profileForField,
} from './draft'

vi.mock('@/api/step-up', () => ({
  ensureStepUp: vi.fn().mockResolvedValue(undefined),
}))

const snapshot: GatewaySettingsSnapshot = {
  configRevision: 17,
  codexPrivacyPolicy: { enabled: false, onError: 'skip_rule', rules: [] },
  requestLocationEnabled: false,
  requestLocation: {
    country: 'US',
    region: 'Fixture',
    city: 'Fixture',
    timezone: 'UTC',
  },
  refreshMarginSeconds: 300,
  refreshConcurrency: 2,
  maxConcurrentPerAccount: 5,
  maxWaitingPerKey: 8,
  maxWaitingPerAccount: 4,
  concurrencyWaitTimeoutSeconds: 15,
  openaiGuardianReservedConcurrency: 1,
  openaiAccountAffinity: 'strict',
  openaiAffinityConcurrencyWaitSeconds: 3,
  maxAccountRotations: 3,
  openaiSessionAffinityTtlHours: 24,
  responsesMaxDecompressedBodyBytes: 67_108_864,
  minCodexDesktopVersion: '26.825.6671',
  minCodexCliVersion: '0.40.0',
  smartScheduling: {
    loadWeight: 1,
    quotaWeight: 0.8,
    healthWeight: 1,
    latencyWeight: 0.5,
    resetWeight: 0,
    queueWeight: 0,
  },
  usageRetentionDays: 7,
  opsEventRetentionDays: 30,
  auditRetentionDays: 90,
  accountAutoFreezeEnabled: false,
  accountAutoFreezeThreshold: 3,
  accountAutoFreezeWindowSeconds: 300,
  accountAutoFreezeDurationSeconds: 600,
  accountAutoFreezeProbeEnabled: false,
  accountAutoFreezeProbeModel: null,
  accountAutoFreezeAdaptiveConcurrency: false,
  accountWarmupEnabled: false,
  accountWarmupScheduleTime: '08:00',
  accountWarmupModel: null,
  resetCreditLeadMinutes: 60,
  resetCreditMaxWeeklyRemainingPercent: null,
  modelMappings: { 'fixture-model': 'fixture-upstream' },
  providerRequestProfiles: {},
  rotationStrategy: 'smart',
}

afterEach(() => {
  vi.unstubAllGlobals()
  useIdentitySession.getState().clear()
})

test('replacement retains loaded revision and unedited policy fields without GET metadata', () => {
  const loaded = gatewaySettingsSchema.parse({
    ...snapshot,
    providerRequestProfiles: { fixture: { secret: 'fixture-value' } },
    openaiClientProfile: { secret: 'fixture-value' },
    updatedAt: 'fixture',
  })
  const draft = gatewayDraft(loaded)
  const replacement = gatewayReplacement(draft, gatewayDraft(loaded))
  const { providerRequestProfiles: _profiles, ...runtime } = snapshot
  expect(replacement).toEqual({
    ...runtime,
    maxConcurrentPerAccount: 0,
    maxWaitingPerKey: 0,
    maxWaitingPerAccount: 0,
    concurrencyWaitTimeoutSeconds: 30,
  })
  expect(replacement).not.toHaveProperty('providerRequestProfiles')
  expect(replacement).not.toHaveProperty('openaiClientProfile')
})

test('real bounds reject unsafe integers and invalid retention periods', () => {
  const draft = gatewayDraft(snapshot)
  expect(gatewayErrors(draft)).toEqual({})
  draft.usageRetentionDays = '365'
  expect(gatewayErrors(draft)).toEqual({})
  expect(gatewayReplacement(draft).usageRetentionDays).toBe(365)
  expect(
    gatewaySettingsSchema.safeParse({ ...snapshot, usageRetentionDays: 365 })
      .success
  ).toBe(true)
  draft.usageRetentionDays = '366'
  expect(gatewayErrors(draft)).toEqual({
    usageRetentionDays: 'numberError',
  })
  expect(
    gatewaySettingsSchema.safeParse({ ...snapshot, usageRetentionDays: 366 })
      .success
  ).toBe(false)
  expect(
    gatewaySettingsSchema.safeParse({
      ...snapshot,
      configRevision: Number.MAX_SAFE_INTEGER + 1,
    }).success
  ).toBe(false)
})

test('Preferred account wait defaults to three seconds and accepts 0 through 10', () => {
  const loaded = gatewaySettingsSchema.parse({
    ...snapshot,
    openaiAffinityConcurrencyWaitSeconds: undefined,
  })
  const draft = gatewayDraft(loaded)
  expect(draft.openaiAffinityConcurrencyWaitSeconds).toBe('3')
  for (const value of ['0', '10']) {
    draft.openaiAffinityConcurrencyWaitSeconds = value
    expect(gatewayErrors(draft)).toEqual({})
    expect(gatewayReplacement(draft).openaiAffinityConcurrencyWaitSeconds).toBe(
      Number(value)
    )
  }
  for (const value of ['', '-1', '11', '1.5']) {
    draft.openaiAffinityConcurrencyWaitSeconds = value
    expect(gatewayErrors(draft).openaiAffinityConcurrencyWaitSeconds).toBe(
      'numberError'
    )
  }
})

test('probe models validate against the real fields', () => {
  const draft = gatewayDraft(snapshot)
  expect(gatewayErrors(draft)).toEqual({})
  draft.accountAutoFreezeProbeModel = ' fixture-model'
  expect(gatewayErrors(draft)).toEqual({
    accountAutoFreezeProbeModel: 'modelError',
  })
  expect(profileForField('accountAutoFreezeThreshold')).toBeUndefined()
  expect(profileForField('profile.gemini')).toBe('gemini')
})

test('runtime API sends an exact replacement with CSRF and retains conflict as an error', async () => {
  useIdentitySession.getState().setSession({
    id: 'fixture-management-session',
    audience: 'management',
    tenant_id: null,
    user_id: null,
    principal_id: 'fixture-operator',
    expires_at: '2099-01-01T00:00:00Z',
    csrf_token: 'synthetic-csrf',
  })
  const fetch = vi.fn((_url: RequestInfo | URL, _init?: RequestInit) =>
    Promise.resolve(
      Response.json({
        code: 200,
        message: 'ok',
        data: { ...snapshot, configRevision: 18 },
      })
    )
  )
  vi.stubGlobal('fetch', fetch)
  const result = await gatewaySettingsApi.replace(snapshot)
  expect(result.configRevision).toBe(18)
  expect(fetch.mock.calls[0]?.[0]).toBe('/api/admin/settings/update')
  const init = fetch.mock.calls[0]?.[1]
  expect(init?.method).toBe('POST')
  expect(new Headers(init?.headers).get('X-CSRF-Token')).toBe('synthetic-csrf')
  expect(JSON.parse(String(init?.body))).toEqual(snapshot)
  fetch.mockImplementation(() =>
    Promise.resolve(
      Response.json({ code: 409, message: 'fixture conflict' }, { status: 409 })
    )
  )
  await expect(gatewaySettingsApi.replace(snapshot)).rejects.toMatchObject({
    status: 409,
  })
  expect(fetch).toHaveBeenCalledTimes(2)
})

test('runtime API rejects customer access and unsafe inherited policy numbers before writing', async () => {
  useIdentitySession.getState().setSession({
    id: 'fixture-customer-session',
    audience: 'customer',
    tenant_id: 'fixture-tenant',
    user_id: 'fixture-user',
    principal_id: null,
    expires_at: '2099-01-01T00:00:00Z',
  })
  const fetch = vi.fn()
  vi.stubGlobal('fetch', fetch)
  await expect(gatewaySettingsApi.load()).rejects.toMatchObject({ status: 401 })
  await expect(
    gatewaySettingsApi.replace({
      ...snapshot,
      codexPrivacyPolicy: {
        enabled: true,
        onError: 'skip_rule',
        rules: [
          {
            id: 'unsafe',
            name: 'unsafe',
            enabled: true,
            steps: [
              {
                scope: 'request_body',
                selector: '$.fixture',
                action: 'set_value',
                pattern: null,
                replacement: '',
                value: Number.MAX_SAFE_INTEGER + 1,
                replaceAll: false,
                caseInsensitive: false,
                multiLine: false,
              },
            ],
          },
        ],
      },
    })
  ).rejects.toThrow()
  expect(fetch).not.toHaveBeenCalled()
})

test('cancelling authentication never writes and permits a later retry', async () => {
  useIdentitySession.getState().setSession({
    id: 'fixture-management-session',
    audience: 'management',
    tenant_id: null,
    user_id: null,
    principal_id: 'fixture-operator',
    expires_at: '2099-01-01T00:00:00Z',
    csrf_token: 'synthetic-csrf',
  })
  const fetch = vi.fn(() =>
    Promise.resolve(
      Response.json({
        code: 200,
        message: 'ok',
        data: { ...snapshot, configRevision: 18 },
      })
    )
  ).mockResolvedValueOnce(
    Response.json({ errorKey: 'identity.step_up_required' }, { status: 403 })
  )
  vi.stubGlobal('fetch', fetch)
  vi.mocked(ensureStepUp).mockRejectedValueOnce(
    new Error('Verification cancelled')
  )
  await expect(gatewaySettingsApi.replace(snapshot)).rejects.toBeInstanceOf(
    PlatformPreflightError
  )
  expect(fetch).toHaveBeenCalledTimes(1)
  await expect(gatewaySettingsApi.replace(snapshot)).resolves.toMatchObject({
    configRevision: 18,
  })
  expect(fetch).toHaveBeenCalledTimes(2)
})

test('provider updates are scoped to changed providers and preserve unknown configurations', () => {
  const saved = gatewayDraft({
    ...snapshot,
    smartSchedulingDefaults: snapshot.smartScheduling,
    providerRequestProfiles: {
      fixture: { future: true },
      openai: {
        mode: 'custom',
        userAgent: 'fixture/1.0',
        originator: 'fixture',
        codexVersion: '1.0.0',
      },
      xai: {
        versionMode: 'latest',
        clientVersion: null,
        clientIdentifier: 'grok-shell',
        clientMode: 'headless',
        targetOs: 'linux',
        targetArch: 'x86_64',
      },
    },
  })
  const draft = structuredClone(saved)
  draft.refreshConcurrency = '9'
  expect(gatewayReplacement(draft, saved)).not.toHaveProperty(
    'providerRequestProfiles'
  )
  expect(gatewayReplacement(draft, saved)).not.toHaveProperty(
    'smartSchedulingDefaults'
  )
  draft.providerRequestProfiles.xai = {
    ...draft.providerRequestProfiles.xai,
    targetArch: 'aarch64',
  }
  expect(gatewayReplacement(draft, saved).providerRequestProfiles).toEqual({
    xai: draft.providerRequestProfiles.xai,
  })
  delete draft.providerRequestProfiles.openai
  expect(gatewayReplacement(draft, saved).providerRequestProfiles).toEqual({
    xai: draft.providerRequestProfiles.xai,
    openai: null,
  })
  expect(draft.providerRequestProfiles.fixture).toEqual({ future: true })
})

test('saving editable fields preserves enabled warmup and other runtime settings', () => {
  const loaded = gatewaySettingsSchema.parse({
    ...snapshot,
    accountWarmupEnabled: true,
    accountWarmupScheduleTime: '08:00,23:59',
    accountWarmupModel: 'fixture-model',
    resetCreditMaxWeeklyRemainingPercent: 0,
  })
  const saved = gatewayDraft(loaded)
  const draft = { ...saved, refreshConcurrency: '4' }
  expect(gatewayErrors(draft, saved)).toEqual({})
  const { providerRequestProfiles: _profiles, ...runtime } = loaded
  expect(gatewayReplacement(draft, saved)).toEqual({
    ...runtime,
    refreshConcurrency: 4,
    maxConcurrentPerAccount: 0,
    maxWaitingPerKey: 0,
    maxWaitingPerAccount: 0,
    concurrencyWaitTimeoutSeconds: 30,
  })
  draft.smartScheduling = {
    loadWeight: 0,
    quotaWeight: 0,
    healthWeight: 0,
    latencyWeight: 0,
    resetWeight: 0,
    queueWeight: 0,
  }
  expect(gatewayErrors(draft, saved)).toEqual({
    smartScheduling: 'weightsError',
  })
})
