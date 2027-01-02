import { z } from 'zod'
import { qualityProbeSchema } from './contracts/settings'
import {
  privacyPolicySchema,
  requestLocationSchema,
} from './contracts/codex'
import { ApiError } from './errors'
import { platformRequest } from './platform-client'

const uint = z.number().int().nonnegative().max(Number.MAX_SAFE_INTEGER)
const u32Max = 4_294_967_295
const u32 = uint.max(u32Max)
export const gatewayNumericFields = {
  softMaxTenantsPerAccount: { min: 0, max: 64 },
  refreshMarginSeconds: { min: 1, max: Number.MAX_SAFE_INTEGER },
  refreshConcurrency: { min: 0, max: u32Max },
  maxAccountRotations: { min: 0, max: 31 },
  openaiAffinityConcurrencyWaitSeconds: { min: 0, max: 10 },
  usageRetentionDays: { min: 1, max: 365 },
  opsEventRetentionDays: { min: 1, max: u32Max },
  auditRetentionDays: { min: 1, max: u32Max },
  accountAutoFreezeThreshold: { min: 2, max: 1000 },
  accountAutoFreezeWindowSeconds: { min: 60, max: 3600 },
  accountAutoFreezeDurationSeconds: { min: 300, max: 604800 },
} as const
const gatewayNumber = (field: keyof typeof gatewayNumericFields) => {
  const { min, max } = gatewayNumericFields[field]
  return z.number().int().min(min).max(max)
}
export const retryableHttpStatusesSchema = z
  .array(z.number().int().min(400).max(599))
  .max(20)
  .refine((codes) => codes.every((code, i) => i === 0 || codes[i - 1] < code))
function safeJsonNumbers(value: unknown): boolean {
  if (typeof value === 'number')
    return Number.isFinite(value) && Math.abs(value) <= Number.MAX_SAFE_INTEGER
  if (Array.isArray(value)) return value.every(safeJsonNumbers)
  if (value && typeof value === 'object')
    return Object.values(value).every(safeJsonNumbers)
  return true
}
const preservedJson = z.json().refine(safeJsonNumbers)
const requestProfileSchema = z.record(z.string(), preservedJson)
const weight = z
  .number()
  .min(0)
  .max(10)
  .refine((value) => Math.round(value * 10) / 10 === value)
export const smartSchedulingSchema = z
  .object({
    loadWeight: weight,
    quotaWeight: weight,
    healthWeight: weight,
    latencyWeight: weight,
    resetWeight: weight,
    queueWeight: weight,
  })
  .refine((value) => Object.values(value).some((weight) => weight > 0))

// Read metadata separately; writes only include changed provider configurations.
export const gatewaySettingsSchema = z.object({
  softMaxTenantsPerAccount: gatewayNumber('softMaxTenantsPerAccount'),
  qualityProbe: qualityProbeSchema,
  configRevision: uint.positive(),
  codexPrivacyPolicy: privacyPolicySchema.refine(safeJsonNumbers),
  requestLocationEnabled: z.boolean(),
  requestLocation: requestLocationSchema,
  refreshMarginSeconds: gatewayNumber('refreshMarginSeconds'),
  refreshConcurrency: gatewayNumber('refreshConcurrency'),
  maxConcurrentPerAccount: u32,
  maxWaitingPerKey: u32.max(1000),
  maxWaitingPerAccount: u32.max(1000),
  concurrencyWaitTimeoutSeconds: u32.min(1).max(120),
  openaiGuardianReservedConcurrency: u32,
  openaiAccountAffinity: z.enum(['relaxed', 'preferred', 'strict']),
  openaiAffinityConcurrencyWaitSeconds: gatewayNumber('openaiAffinityConcurrencyWaitSeconds').default(3),
  maxAccountRotations: gatewayNumber('maxAccountRotations'),
  retryableHttpStatuses: retryableHttpStatusesSchema.default([]),
  openaiSessionAffinityTtlHours: u32.min(1).max(720),
  responsesMaxDecompressedBodyBytes: uint.positive(),
  minCodexDesktopVersion: z.string().nullable(),
  minCodexCliVersion: z.string().nullable(),
  smartScheduling: smartSchedulingSchema,
  smartSchedulingDefaults: smartSchedulingSchema.optional(),
  providerRequestProfiles: z.record(z.string(), requestProfileSchema),
  usageRetentionDays: gatewayNumber('usageRetentionDays'),
  opsEventRetentionDays: gatewayNumber('opsEventRetentionDays'),
  auditRetentionDays: gatewayNumber('auditRetentionDays'),
  accountAutoFreezeEnabled: z.boolean(),
  accountAutoFreezeThreshold: gatewayNumber('accountAutoFreezeThreshold'),
  accountAutoFreezeWindowSeconds: gatewayNumber('accountAutoFreezeWindowSeconds'),
  accountAutoFreezeDurationSeconds: gatewayNumber('accountAutoFreezeDurationSeconds'),
  accountAutoFreezeProbeEnabled: z.boolean(),
  accountAutoFreezeProbeModel: z.string().nullable(),
  accountAutoFreezeAdaptiveConcurrency: z.boolean(),
  accountWarmupEnabled: z.boolean(),
  accountWarmupScheduleTime: z.string(),
  accountWarmupModel: z.string().nullable(),
  resetCreditLeadMinutes: u32.min(1).max(1440),
  resetCreditMaxWeeklyRemainingPercent: u32.max(100).nullable(),
  modelMappings: z.record(z.string(), z.string()),
  rotationStrategy: z.enum([
    'smart',
    'quota_reset_priority',
    'round_robin',
    'sticky',
  ]),
})

export type GatewaySettingsSnapshot = z.infer<typeof gatewaySettingsSchema>
const gatewaySettingsUpdateSchema = gatewaySettingsSchema
  .omit({
    providerRequestProfiles: true,
    smartSchedulingDefaults: true,
  })
  .extend({
    providerRequestProfiles: z
      .record(z.string(), requestProfileSchema.nullable())
      .optional(),
  })
export type GatewaySettingsUpdate = z.infer<typeof gatewaySettingsUpdateSchema>

type GatewayWriteResult =
  | { kind: 'committed'; snapshot: GatewaySettingsSnapshot }
  | { kind: 'unsent'; error: unknown }
  | { kind: 'rejected'; error: ApiError }
  | { kind: 'unknown'; error: unknown }

const rejectionStatuses = [400, 401, 403, 404, 409, 412, 413, 415, 422, 429]

export const gatewaySettingsApi = {
  load: async (signal?: AbortSignal): Promise<GatewaySettingsSnapshot> =>
    gatewaySettingsSchema.parse(
      await platformRequest<unknown>('/settings', { signal })
    ),
  replace: async (
    settings: GatewaySettingsUpdate,
    signal?: AbortSignal
  ): Promise<GatewayWriteResult> => {
    let delivered = false
    try {
      const body = gatewaySettingsUpdateSchema.parse(settings)
      const data = await platformRequest<unknown>('/settings/update', {
        method: 'POST',
        body,
        signal,
        onDelivery: (phase) => { delivered = phase === 'dispatched' },
      })
      const snapshot = gatewaySettingsSchema.parse(data)
      if (snapshot.configRevision <= body.configRevision)
        throw new Error('Gateway write response did not advance the revision')
      return { kind: 'committed', snapshot }
    } catch (error) {
      if (!delivered) return { kind: 'unsent', error }
      if (error instanceof ApiError && rejectionStatuses.includes(error.status))
        return { kind: 'rejected', error }
      return { kind: 'unknown', error }
    }
  },
}
