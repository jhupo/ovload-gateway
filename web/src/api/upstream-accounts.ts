import type { UpstreamProvider } from '@/lib/upstream-platforms'
import { platformRequest } from './platform-client'

export type ModelAccess = {
  mode: 'all' | 'allowlist' | 'denylist'
  models: string[]
}
export type RelativeTimeView =
  | { kind: 'just_now' }
  | { kind: 'elapsed'; value: number; unit: 'minute' | 'hour' | 'day' }
  | { kind: 'absolute'; value: string }
export type GeminiQuotaObservation = {
  planObservation: {
    paidTier: string | null
    currentTier: string | null
    observedAt: string
  } | null
  planRefreshFailed: boolean
  catalogFailure?: {
    attemptedAt: string
    channel?: string | null
    source?: string | null
    observationId?: string | null
    credentialRevision?: number | null
    projectReference?: string | null
    reason: string
    httpStatus: number | null
  } | null
  catalogObservation: {
    discoveredModelIds: string[]
    selectableModelIds: string[]
    observedAt?: string | null
    projectReference?: string | null
    observationId?: string | null
    channel?: string | null
    source?: string | null
    credentialRevision?: number | null
    httpStatus?: number | null
    unrecognizedFields?: string[]
    decisions?: GeminiModelDecision[]
  } | null
}
export type GeminiModelDecision = {
  id: string
  displayName: string | null
  reason: string
  operations: string[]
  sources: string[]
  pricingParent: string | null
  thinkingLevel: string | null
  quotaGroup: string | null
  sortOrder: number | null
  sortLabels: string[]
  tieredCandidates: string[]
}
export type GroupCatalogDiagnostics = {
  groupEnabled: boolean
  accountInScope: boolean
  configRevision: number
  rows: {
    modelId: string
    publicModelId: string
    groupAuthorized: boolean
    priced: boolean
    published: boolean
    reason: string
  }[]
}
export type ClientOsFamily = 'windows' | 'macos' | 'linux'
export type AccountOsPersona =
  | { mode: 'auto'; os?: ClientOsFamily }
  | { mode: 'pinned'; os: ClientOsFamily }
export type AccountQualityState = 'unknown' | 'normal' | 'suspected' | 'degraded'
export type AccountQualityStatus = {
  state: AccountQualityState
  score: number
  total: number
  reasoningTokens: number | null
  model: string | null
  checkedAt: string | null
  deferredUntil: string | null
  consecutiveSuspected: number
  consecutiveErrors: number
  lastProbeError: string | null
  scheduleOverride: boolean | null
  revision: number
}

export type AccountQualityProbeStart = {
  accountId: string
  model: string
  probing: boolean
  qualityStatus: AccountQualityStatus | null
}

export type UpstreamAccount = {
  clientOsPersona: AccountOsPersona
  qualityProbing?: boolean
  qualityStatus: AccountQualityStatus | null
  configRevision: number
  id: string
  name: string
  email: string | null
  provider: string
  notes: string | null
  enabled: boolean
  status: string
  authenticationKind: string
  hasRefreshToken: boolean
  groups: { id: string; name: string; enabled: boolean }[]
  outboundProxyId: string | null
  outboundProxyEndpoint: string | null
  concurrencyLimit: number | null
  capacity: { usedSlots: number | null; totalSlots: number | null }
  weight: number
  modelAccess: ModelAccess
  planType: string | null
  planTypeDisplay: string
  errorReason: string | null
  errorMessage: string | null
  accessTokenExpiresAt: string | null
  nextRefreshAtDisplay: string | null
  addedAt: string
  updatedAt: string
  capabilities: {
    quota: boolean
    quotaRefresh: boolean
    profile: boolean
    subscription: boolean
    avatar: boolean
    resetCredits: boolean
    consumeResetCredit: boolean
  }
  quota: {
    limitReached: boolean
    rateLimitedUntil: string | null
    rateLimitRecoveryDisplay: string | null
    rateLimitReason: 'capacity_freeze' | 'upstream_rate_limit' | null
    recoveryProbeRequired: boolean
    gemini?: GeminiQuotaObservation | null
    refreshedAt: string | null
    refreshedAtRelative: RelativeTimeView | null
    credits: {
      hasCredits: boolean
      unlimited: boolean
      balance: string | null
    } | null
    windows: {
      key: string
      group?: string
      limitId?: string | null
      limitName?: string | null
      role?: 'primary' | 'secondary' | 'monthly' | null
      windowSeconds?: number | null
      labelDisplay: string
      windowLabelDisplay?: string
      usedPercent: number | null
      limitReached?: boolean
      resetAtDisplay: string
    }[]
  }
  usage: {
    retailChargeUsd?: string | null
    requestCount: number | null
    imageRequestCount: number | null
    imageRequestFailedCount: number | null
    imageInputTokens: number | null
    imageOutputTokens: number | null
    partialCostCount: number | null
    inputTokens: number | null
    outputTokens: number | null
    cachedInputTokens: number | null
    reasoningOutputTokens: number | null
    cacheWriteInputTokens: number | null
    totalTokens: number | null
    lastUsedAt: string | null
    lastUsedAtRelative: RelativeTimeView | null
    costEstimateStatus: string
    knownCostCount?: number | null
    unknownCostCount?: number | null
    costs: { currency: string; estimatedAmount: string }[]
    models: {
      model: string
      requestCount: number
      successRate: number | null
      inputTokens: number | null
      outputTokens: number | null
      cachedInputTokens: number | null
      billingAmountUsd: string | null
      costEstimateStatus: string
      knownCostCount?: number | null
      unknownCostCount?: number | null
      lastUsedAt: string
      lastUsedAtRelative: RelativeTimeView
    }[]
  }
}
export type AccountPersonalInfo = {
  profile: {
    displayName: string | null
    username: string | null
    imageUrl: string | null
    planType?: string | null
    hasStatsError: boolean
    summary: {
      totalTextTokens: number | null
      peakTokens: number | null
      longestTaskDurationMs: number | null
      currentStreakDays: number | null
      longestStreakDays: number | null
    }
    activityCalendar: {
      rangeLabel: string
      weeks: {
        key: string
        monthLabel: string | null
        cells: {
          date: string
          dateDisplay: string
          tokens: number
          isFuture: boolean
        }[]
      }[]
    } | null
    dailyUsage: { date: string; tokens: number }[] | null
    activityInsights: {
      fastModePercent: number | null
      reasoningEffort: string | null
      reasoningEffortPercent: number | null
      skillsExplored: number | null
      totalSkillsUsed: number | null
      totalThreads: number | null
      invocations:
        | {
            type: string
            pluginId: string | null
            pluginName: string | null
            skillId: string | null
            skillName: string | null
            usageCount: number | null
          }[]
        | null
    }
  } | null
  profileError: string | null
  subscriptionError?: string | null
  subscription: {
    startsAt: string | null
    startsAtDisplay: string | null
    expiresAt: string
    expiresAtDisplay: string
    willRenew: boolean | null
    billingPeriod: string | null
    billingCurrency: string | null
    observedAt: string
    observedAtDisplay: string
  } | null
}
export type AccountResetCredit = {
  id: string
  status: string | null
  title: string | null
  expiresAt: string | null
  expiresAtDisplay: string | null
  resetType: string | null
}
export type AccountResetCredits = {
  availableCount: number
  credits: AccountResetCredit[]
}
export type ConsumeResetCredit = {
  accountId: string
  creditId?: string
  redeemRequestId: string
}
export type NumberedPage<T> = {
  items: T[]
  page: { page: number; pageSize: number; total: number; totalPages: number }
}
type AccountSummary = {
  total: number
  normal: number
  quotaExhausted: number
  rateLimited: number
  disabled: number
  error: number
}
export type AccountSettings = {
  clientOsPersona?: AccountOsPersona
  qualityScheduleOverride?: boolean | null
  notes: string
  enabled: boolean
  concurrencyLimit: number | null
  weight: number
  modelAccess: ModelAccess
  groupIds: string[]
}
type SavedProxy = {
  id: string
  name: string
  enabled: boolean
  endpoint: string
}
type AccountGroupOption = { id: string; name: string; enabled: boolean }
export type AuthorizationFlow = {
  flowId: string
  authorizationUrl: string
  expiresAt: string
}
export type AccountUpstreamProtocol = 'responses' | 'chat_completions'
export type AccountConnection = {
  baseUrl?: string
  transport: 'http' | 'prefer_websocket'
  allowFastMode?: boolean
  apiKey?: string
  upstreamProtocol?: AccountUpstreamProtocol
}
type AccountDetail = {
  account: UpstreamAccount
  credentialConfiguration?: {
    base_url?: string
    transport: 'http' | 'prefer_websocket'
    allow_fast_mode?: boolean
    upstream_protocol?: AccountUpstreamProtocol
  }
}
type AccountConcurrencyEntry = {
  leaseId: string
  requestId: string | null
  clientKeyId: string | null
  clientKeyName: string | null
  model: string | null
  clientIp: string | null
  startedAt: string | null
  startedAtDisplay: string | null
  occupiedMs: number | null
}
type AccountConcurrencyPage = {
  accountId: string
  entries: AccountConcurrencyEntry[]
  total: number
  page: number
  pageSize: number
  observedAt: string
}
export function settingsFor(account: UpstreamAccount): AccountSettings {
  return {
    notes: account.notes ?? '',
    enabled: account.enabled,
    concurrencyLimit: account.concurrencyLimit,
    weight: account.weight,
    modelAccess: account.modelAccess,
    groupIds: account.groups.map((group) => group.id),
  }
}
export const upstreamAccounts = {
  groupCatalog: (accountId: string, groupId: string, signal: AbortSignal) =>
    platformRequest<GroupCatalogDiagnostics>(
      `/account-groups/catalog-diagnostics?${new URLSearchParams({ accountId, groupId })}`,
      { signal }
    ),
  list: (query: URLSearchParams, signal?: AbortSignal) =>
    platformRequest<
      NumberedPage<UpstreamAccount> & {
        configRevision: number
        summary: AccountSummary
      }
    >(`/accounts?${query}`, {
      signal,
    }),
  runQualityProbe: (id: string, body?: { model?: string; reasoningEffort?: string }) =>
    platformRequest<AccountQualityProbeStart>(
      `/accounts/${encodeURIComponent(id)}/quality-probe`,
      { method: 'POST', body }
    ),
  detail: (id: string, signal?: AbortSignal) =>
    platformRequest<AccountDetail>(
      `/accounts/detail?${new URLSearchParams({ accountId: id })}`,
      { signal }
    ),
  concurrency: (id: string, page = 1, pageSize = 20, signal?: AbortSignal) =>
    platformRequest<AccountConcurrencyPage>(
      `/accounts/concurrency?${new URLSearchParams({ accountId: id, page: String(page), pageSize: String(pageSize) })}`,
      { signal }
    ),
  groups: (
    search: string,
    page: number,
    signal?: AbortSignal,
    platform?: string
  ) =>
    platformRequest<NumberedPage<AccountGroupOption>>(
      `/account-groups?${new URLSearchParams({ search, page: String(page), pageSize: '50', ...(platform ? { platform } : {}) })}`,
      { signal }
    ),
  proxies: (search: string, page: number, signal?: AbortSignal) =>
    platformRequest<NumberedPage<SavedProxy>>(
      `/proxies?${new URLSearchParams({ search, page: String(page), pageSize: '50' })}`,
      { signal }
    ),
  update: (
    account: UpstreamAccount,
    settings: AccountSettings,
    proxyId: string,
    connection?: AccountConnection,
    name?: string
  ) =>
    platformRequest('/accounts/update', {
      method: 'POST',
      body: {
        accountId: account.id,
        ...(name !== undefined ? { name } : {}),
        configRevision: account.configRevision,
        ...settings,
        outboundProxyId: proxyId,
        ...(connection ? { connection } : {}),
      },
    }),
  batchUpdate: (
    configRevision: number,
    accountIds: string[],
    changes: Partial<AccountSettings> & { outboundProxyId?: string }
  ) =>
    platformRequest('/accounts/batch-update', {
      method: 'POST',
      body: { configRevision, accountIds, ...changes },
    }),
  removeMany: (provider: string, accountIds: string[]) =>
    platformRequest('/accounts/delete', {
      method: 'POST',
      body: { provider, accountIds },
    }),
  recover: (accountId: string) =>
    platformRequest('/accounts/recover', { method: 'POST', body: { accountId } }),
  refresh: (id: string) =>
    platformRequest('/accounts/refresh', {
      method: 'POST',
      body: { accountId: id },
    }),
  refreshQuota: (id: string) =>
    platformRequest('/accounts/quota/refresh', {
      method: 'POST',
      timeoutMs: 45000,
      body: { accountId: id },
    }),
  previewModels: (
    provider: UpstreamProvider,
    baseUrl: string,
    apiKey: string,
    proxyId: string,
    signal?: AbortSignal
  ) =>
    platformRequest<{ models: { id: string; label: string }[] }>(
      '/accounts/models/preview',
      {
        method: 'POST',
        timeoutMs: 45000,
        signal,
        body: {
          provider,
          data: {
            schema_version: 1,
            name: 'Model discovery',
            base_url: baseUrl,
            api_key: apiKey,
          },
          ...(proxyId ? { outboundProxyId: proxyId } : {}),
        },
      }
    ),
  testModels: (id: string, signal?: AbortSignal) =>
    platformRequest<{
      models: {
        id: string
        label: string
        kind: 'text' | 'image'
        compact?: boolean
      }[]
    }>('/accounts/connection-test/models', {
      method: 'POST',
      timeoutMs: 45000,
      signal,
      body: { accountId: id },
    }),
  syncModels: (id: string, signal?: AbortSignal) =>
    platformRequest<{ models: { id: string; label: string }[] }>(
      '/accounts/models/refresh',
      { method: 'POST', timeoutMs: 45000, signal, body: { accountId: id } }
    ),
  models: (id: string, signal?: AbortSignal) =>
    platformRequest<{ models: { id: string; label: string }[] }>(
      `/accounts/models?${new URLSearchParams({ accountId: id })}`,
      { signal }
    ),
  personalInfo: (id: string, signal?: AbortSignal) =>
    platformRequest<AccountPersonalInfo>(
      `/accounts/personal-info?${new URLSearchParams({ accountId: id })}`,
      { signal }
    ),
  resetCredits: (id: string, signal?: AbortSignal) =>
    platformRequest<AccountResetCredits>(
      `/accounts/reset-credits?${new URLSearchParams({ accountId: id })}`,
      { signal }
    ),
  consumeResetCredit: (command: ConsumeResetCredit) =>
    platformRequest<{ code: string; credit: AccountResetCredit | null }>(
      '/accounts/reset-credits',
      { method: 'POST', body: command }
    ),
  import: (
    provider: UpstreamProvider,
    data: Record<string, unknown>,
    settings: AccountSettings,
    proxyId: string
  ) =>
    platformRequest<{ importedCount: number; accountIds: string[] }>(
      '/accounts/import',
      {
        method: 'POST',
        body: {
          provider,
          data,
          settings,
          ...(proxyId ? { outboundProxyId: proxyId } : {}),
        },
      }
    ),
  startAuthorization: (
    provider: UpstreamProvider,
    name: string,
    proxyId: string,
    accountId?: string
  ) =>
    platformRequest<AuthorizationFlow>('/accounts/oauth/start', {
      method: 'POST',
      body: {
        provider,
        name,
        outboundProxyId: proxyId,
        ...(accountId ? { accountId } : {}),
      },
    }),
  completeAuthorization: (
    provider: UpstreamProvider,
    flowId: string,
    callbackUrl: string,
    settings?: AccountSettings
  ) =>
    platformRequest<{ accountId: string }>('/accounts/oauth/complete', {
      method: 'POST',
      timeoutMs: 120_000,
      body: {
        provider,
        flowId,
        callbackUrl,
        ...(settings ? { settings } : {}),
      },
    }),
}
