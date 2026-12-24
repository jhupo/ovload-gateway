import {
  retryableHttpStatusesSchema,
  smartSchedulingSchema,
  usageRetentionDaysLimits,
  type GatewaySettingsSnapshot,
  type GatewaySettingsUpdate,
} from '@/api/gateway-settings'

const u32Max = 4_294_967_295
const disabledConcurrencySettings = {
  maxConcurrentPerAccount: 0,
  maxWaitingPerKey: 0,
  maxWaitingPerAccount: 0,
  concurrencyWaitTimeoutSeconds: 30,
}
export const numericFields = {
  refreshMarginSeconds: { min: 1, max: Number.MAX_SAFE_INTEGER },
  refreshConcurrency: { min: 0, max: u32Max },
  maxAccountRotations: { min: 0, max: 31 },
  openaiAffinityConcurrencyWaitSeconds: { min: 0, max: 10 },
  usageRetentionDays: usageRetentionDaysLimits,
  opsEventRetentionDays: { min: 1, max: u32Max },
  auditRetentionDays: { min: 1, max: u32Max },
  accountAutoFreezeThreshold: { min: 2, max: 1000 },
  accountAutoFreezeWindowSeconds: { min: 60, max: 3600 },
  accountAutoFreezeDurationSeconds: { min: 300, max: 604800 },
} as const
export type NumericField = keyof typeof numericFields
type TextField = 'accountAutoFreezeProbeModel' | 'retryableHttpStatuses'
export type GatewayFieldName =
  | NumericField
  | TextField
  | 'smartScheduling'
export type GatewayErrors = Partial<Record<GatewayFieldName, string>>
export type GatewayDraft = Omit<
  GatewaySettingsSnapshot,
  NumericField | TextField
> &
  Record<NumericField | TextField, string>

export function gatewayDraft(snapshot: GatewaySettingsSnapshot): GatewayDraft {
  return {
    ...snapshot,
    ...disabledConcurrencySettings,
    refreshMarginSeconds: String(snapshot.refreshMarginSeconds),
    refreshConcurrency: String(snapshot.refreshConcurrency),
    maxAccountRotations: String(snapshot.maxAccountRotations),
    retryableHttpStatuses: snapshot.retryableHttpStatuses.join(', '),
    openaiAffinityConcurrencyWaitSeconds: String(snapshot.openaiAffinityConcurrencyWaitSeconds),
    usageRetentionDays: String(snapshot.usageRetentionDays),
    opsEventRetentionDays: String(snapshot.opsEventRetentionDays),
    auditRetentionDays: String(snapshot.auditRetentionDays),
    accountAutoFreezeThreshold: String(snapshot.accountAutoFreezeThreshold),
    accountAutoFreezeWindowSeconds: String(
      snapshot.accountAutoFreezeWindowSeconds
    ),
    accountAutoFreezeDurationSeconds: String(
      snapshot.accountAutoFreezeDurationSeconds
    ),
    accountAutoFreezeProbeModel: snapshot.accountAutoFreezeProbeModel ?? '',
  }
}

function hasControlCharacters(value: string): boolean {
  for (const character of value) {
    const code = character.charCodeAt(0)
    if (code <= 0x1f || code === 0x7f) return true
  }
  return false
}

function retryableStatuses(value: string): number[] {
  if (!value.trim()) return []
  return value
    .split(',')
    .map((code) => (/^\d{3}$/.test(code.trim()) ? Number(code) : NaN))
    .sort((a, b) => a - b)
}

export function gatewayErrors(draft: GatewayDraft): GatewayErrors {
  const errors: GatewayErrors = {}
  for (const key of Object.keys(numericFields) as NumericField[]) {
    const { min, max } = numericFields[key]
    const value = Number(draft[key])
    if (
      !/^\d+$/.test(draft[key]) ||
      !Number.isSafeInteger(value) ||
      value < min ||
      value > max
    )
      errors[key] = 'numberError'
  }
  const model = draft.accountAutoFreezeProbeModel
  if (
    model &&
    (new TextEncoder().encode(model).length > 128 ||
      model !== model.trim() ||
      hasControlCharacters(model))
  )
    errors.accountAutoFreezeProbeModel = 'modelError'
  if (!smartSchedulingSchema.safeParse(draft.smartScheduling).success)
    errors.smartScheduling = 'weightsError'
  if (
    !retryableHttpStatusesSchema.safeParse(
      retryableStatuses(draft.retryableHttpStatuses)
    ).success
  )
    errors.retryableHttpStatuses = 'retryableHttpStatusesError'
  return errors
}

export function gatewayReplacement(draft: GatewayDraft): GatewaySettingsUpdate {
  const {
    providerRequestProfiles: _profiles,
    smartSchedulingDefaults: _defaults,
    ...values
  } = draft
  return {
    ...values,
    refreshMarginSeconds: Number(draft.refreshMarginSeconds),
    refreshConcurrency: Number(draft.refreshConcurrency),
    ...disabledConcurrencySettings,
    maxAccountRotations: Number(draft.maxAccountRotations),
    retryableHttpStatuses: retryableStatuses(draft.retryableHttpStatuses),
    openaiAffinityConcurrencyWaitSeconds: Number(draft.openaiAffinityConcurrencyWaitSeconds),
    usageRetentionDays: Number(draft.usageRetentionDays),
    opsEventRetentionDays: Number(draft.opsEventRetentionDays),
    auditRetentionDays: Number(draft.auditRetentionDays),
    accountAutoFreezeThreshold: Number(draft.accountAutoFreezeThreshold),
    accountAutoFreezeWindowSeconds: Number(
      draft.accountAutoFreezeWindowSeconds
    ),
    accountAutoFreezeDurationSeconds: Number(
      draft.accountAutoFreezeDurationSeconds
    ),
    accountAutoFreezeProbeModel: draft.accountAutoFreezeProbeModel || null,
  }
}
