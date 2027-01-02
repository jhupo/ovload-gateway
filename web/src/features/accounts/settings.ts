import type {
  AccountApiRetryPolicy,
  AccountSettings,
} from '@/api/upstream-accounts'

export type ApiRetryPolicyDraft = {
  poolMode: boolean
  sameAccountMaxRetries: string
  sameAccountRetryStatuses: string
  customErrorCodesEnabled: boolean
  customErrorCodes: string
}

export function defaultApiRetryPolicy(): AccountApiRetryPolicy {
  return {
    poolMode: false,
    sameAccountMaxRetries: 3,
    sameAccountRetryStatuses: [],
    customErrorCodesEnabled: false,
    customErrorCodes: [],
  }
}

export function apiRetryDraft(
  policy?: AccountApiRetryPolicy
): ApiRetryPolicyDraft {
  const effective = policy ?? defaultApiRetryPolicy()
  return {
    poolMode: effective.poolMode,
    sameAccountMaxRetries: String(effective.sameAccountMaxRetries),
    sameAccountRetryStatuses: effective.sameAccountRetryStatuses.join(', '),
    customErrorCodesEnabled: effective.customErrorCodesEnabled,
    customErrorCodes: effective.customErrorCodes.join(', '),
  }
}

export function parseHttpStatusCodes(raw: string): number[] | null {
  if (!raw.trim()) return []
  const codes: number[] = []
  for (const part of raw.split(/[,，]/)) {
    const token = part.trim()
    if (!/^\d{3}$/.test(token)) return null
    const code = Number(token)
    if (code < 100 || code > 599) return null
    codes.push(code)
  }
  const unique = Array.from(new Set(codes)).sort((a, b) => a - b)
  if (unique.length > 32) return null
  return unique
}

export function invalidApiRetryDraft(draft: ApiRetryPolicyDraft): string | null {
  const retries = draft.sameAccountMaxRetries.trim()
  if (!/^\d+$/.test(retries) || Number(retries) > 10)
    return 'sameAccountMaxRetries'
  if (parseHttpStatusCodes(draft.sameAccountRetryStatuses) === null)
    return 'sameAccountRetryStatuses'
  if (parseHttpStatusCodes(draft.customErrorCodes) === null)
    return 'customErrorCodes'
  return null
}

export function toApiRetryPolicy(
  draft: ApiRetryPolicyDraft
): AccountApiRetryPolicy {
  return {
    poolMode: draft.poolMode,
    sameAccountMaxRetries: Number(draft.sameAccountMaxRetries.trim()),
    sameAccountRetryStatuses:
      parseHttpStatusCodes(draft.sameAccountRetryStatuses) ?? [],
    customErrorCodesEnabled: draft.customErrorCodesEnabled,
    customErrorCodes: parseHttpStatusCodes(draft.customErrorCodes) ?? [],
  }
}

export function accountChanges(
  initial: AccountSettings,
  settings: AccountSettings
) {
  const changes = { ...settings }
  const persona = settings.clientOsPersona
  if (
    persona?.mode === initial.clientOsPersona?.mode &&
    persona?.os === initial.clientOsPersona?.os
  )
    delete changes.clientOsPersona
  if (
    JSON.stringify(settings.apiRetryPolicy) ===
    JSON.stringify(initial.apiRetryPolicy)
  )
    delete changes.apiRetryPolicy
  return changes
}

export const defaultSettings: AccountSettings = {
  notes: '',
  enabled: true,
  concurrencyLimit: 8,
  weight: 1,
  groupIds: [],
  modelAccess: { mode: 'all', models: [] },
}

export function invalidSettings(settings: AccountSettings): string | null {
  if (
    settings.notes.length > 500 ||
    Array.from(settings.notes).some(
      (character) => /\p{Cc}/u.test(character) && !'\n\r\t'.includes(character)
    )
  )
    return 'notes'
  if (
    settings.concurrencyLimit !== null &&
    (!Number.isInteger(settings.concurrencyLimit) ||
      settings.concurrencyLimit < 1 ||
      settings.concurrencyLimit > 4294967295)
  )
    return 'concurrencyLimit'
  if (
    !Number.isInteger(settings.weight) ||
    settings.weight < 1 ||
    settings.weight > 100
  )
    return 'weight'
  const access = settings.modelAccess
  if (
    access.models.length > 256 ||
    (access.mode === 'all'
      ? access.models.length !== 0
      : !access.models.length) ||
    access.models.some(
      (model) =>
        !model ||
        new TextEncoder().encode(model).length > 256 ||
        /[\p{Cc}*]/u.test(model)
    )
  )
    return 'models'
  return null
}
