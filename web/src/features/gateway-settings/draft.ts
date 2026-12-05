import {
  requestProfileSchema,
  smartSchedulingSchema,
  usageRetentionDaysLimits,
  type GatewaySettingsSnapshot,
  type GatewaySettingsUpdate,
  type RequestProfile,
} from '@/api/gateway-settings'
import { platformIds, type AccountPlatform } from '@/lib/upstream-platforms'
import { openaiPreset, requestProfileErrors } from './profile-draft'

const u32Max = 4_294_967_295
export const numericFields = {
  refreshMarginSeconds: { min: 1, max: Number.MAX_SAFE_INTEGER },
  refreshConcurrency: { min: 0, max: u32Max },
  maxConcurrentPerAccount: { min: 0, max: u32Max },
  maxWaitingPerKey: { min: 0, max: 1000 },
  maxWaitingPerAccount: { min: 0, max: 1000 },
  concurrencyWaitTimeoutSeconds: { min: 1, max: 120 },
  maxAccountRotations: { min: 0, max: 31 },
  usageRetentionDays: usageRetentionDaysLimits,
  opsEventRetentionDays: { min: 1, max: u32Max },
  auditRetentionDays: { min: 1, max: u32Max },
  accountAutoFreezeThreshold: { min: 2, max: 1000 },
  accountAutoFreezeWindowSeconds: { min: 60, max: 3600 },
  accountAutoFreezeDurationSeconds: { min: 300, max: 604800 },
} as const
export type NumericField = keyof typeof numericFields
type TextField = 'accountAutoFreezeProbeModel'
type ProfileField = `profile.${AccountPlatform}`
export type GatewayFieldName =
  | NumericField
  | TextField
  | 'smartScheduling'
  | ProfileField
export type GatewayErrors = Partial<Record<GatewayFieldName, string>>
export type GatewayDraft = Omit<
  GatewaySettingsSnapshot,
  NumericField | TextField
> &
  Record<NumericField | TextField, string>

export function gatewayDraft(snapshot: GatewaySettingsSnapshot): GatewayDraft {
  return {
    ...snapshot,
    refreshMarginSeconds: String(snapshot.refreshMarginSeconds),
    refreshConcurrency: String(snapshot.refreshConcurrency),
    maxConcurrentPerAccount: String(snapshot.maxConcurrentPerAccount),
    maxWaitingPerKey: String(snapshot.maxWaitingPerKey),
    maxWaitingPerAccount: String(snapshot.maxWaitingPerAccount),
    concurrencyWaitTimeoutSeconds: String(
      snapshot.concurrencyWaitTimeoutSeconds
    ),
    maxAccountRotations: String(snapshot.maxAccountRotations),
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

export function gatewayErrors(
  draft: GatewayDraft,
  saved?: GatewayDraft | null
): GatewayErrors {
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
  for (const provider of platformIds) {
    const profile = draft.providerRequestProfiles[provider]
    if (
      saved &&
      JSON.stringify(profile) ===
        JSON.stringify(saved.providerRequestProfiles[provider])
    )
      continue
    if (Object.keys(requestProfileErrors(provider, profile ?? null)).length)
      errors[profileField(provider)] = 'profileError'
  }
  return errors
}

function profileField(provider: AccountPlatform): ProfileField {
  return `profile.${provider}`
}

export function profileForField(field: GatewayFieldName) {
  return platformIds.find((provider) => profileField(provider) === field)
}

export function gatewayReplacement(
  draft: GatewayDraft,
  saved?: GatewayDraft | null
): GatewaySettingsUpdate {
  const {
    providerRequestProfiles,
    smartSchedulingDefaults: _defaults,
    ...values
  } = draft
  const profileUpdates: Record<string, RequestProfile | null> = {}
  if (saved) {
    for (const provider of platformIds) {
      const profile = providerRequestProfiles[provider]
      const previous = saved.providerRequestProfiles[provider]
      if (JSON.stringify(profile) === JSON.stringify(previous)) continue
      const next =
        profile && provider === 'openai'
          ? requestProfileSchema.parse(openaiPreset(profile))
          : (profile ?? null)
      if (JSON.stringify(next) !== JSON.stringify(previous))
        profileUpdates[provider] = next
    }
  }
  return {
    ...values,
    ...(Object.keys(profileUpdates).length
      ? { providerRequestProfiles: profileUpdates }
      : {}),
    refreshMarginSeconds: Number(draft.refreshMarginSeconds),
    refreshConcurrency: Number(draft.refreshConcurrency),
    maxConcurrentPerAccount: Number(draft.maxConcurrentPerAccount),
    maxWaitingPerKey: Number(draft.maxWaitingPerKey),
    maxWaitingPerAccount: Number(draft.maxWaitingPerAccount),
    concurrencyWaitTimeoutSeconds: Number(draft.concurrencyWaitTimeoutSeconds),
    maxAccountRotations: Number(draft.maxAccountRotations),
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
