import { z } from 'zod'
import type {
  AuditDraft,
  ChannelMonitoringDraft,
  ReferralDraft,
} from './contracts/settings'
import { apiRequest } from './client'
import { ApiError } from './errors'
import type { Audience } from './types'

export type FeatureSettingsValues = {
  audit: AuditDraft
  referral: ReferralDraft
}
export type PageSettingsValues = {
  channelStatusEnabled: boolean
  lotteryEnabled: boolean
  monitoring: ChannelMonitoringDraft
}
export const workspaceVisibilitySchema = z.object({
  recharge: z.boolean(),
  securityAudit: z.boolean(),
  referral: z.boolean(),
  channelStatus: z.boolean(),
  lottery: z.boolean(),
})
export type WorkspaceVisibility = z.infer<typeof workspaceVisibilitySchema>
export type ChannelStatusWindow = '90m' | '24h' | '7d' | '30d'
export type ChannelMonitoringThresholds = {
  samples: number
  errorWarning: number
  errorCritical: number
  ttftTarget: number
  ttftWarning: number
  ttftCritical: number
  cacheWarning: number
  cacheCritical: number
}
type ChannelStatusBucketDto = {
  bucket: string
  status: 'healthy' | 'degraded' | 'down' | 'paused' | 'empty'
  availability: number | null
  cacheRate: number | null
  firstTokenMs: number | null
  requests: number
}
export type ChannelGroupQualityState =
  | 'normal'
  | 'suspected'
  | 'partial'
  | 'degraded'
export type ChannelGroupQuality = {
  state: ChannelGroupQualityState
  normal: number
  suspected: number
  degraded: number
  checkedAt?: string
}
export type ChannelStatusGroupDto = {
  id: string
  name: string
  enabled: boolean
  providerCounts: Record<string, number>
  health: 'healthy' | 'warning' | 'critical' | 'paused' | 'empty' | 'insufficient'
  quality?: ChannelGroupQuality
  availability: number | null
  cacheRate: number | null
  firstTokenMs: number | null
  totalRequests: number
  history: ChannelStatusBucketDto[]
}
export type ChannelStatusSnapshot = {
  window: ChannelStatusWindow
  fetchedAt: string
  summary: {
    availability: number | null
    cacheRate: number | null
  }
  thresholds: ChannelMonitoringThresholds
  groups: ChannelStatusGroupDto[]
}
export type SettingsDocument<T> = {
  revision: number
  values: T
  updated_at: string
}
export type SettingsKind = 'features' | 'pages'

export const workspaceSettingsKey = (kind: SettingsKind, owner: string | undefined) =>
  ['workspace-settings', owner, kind] as const

export function featureSettingsQuery(owner: string | undefined) {
  return {
    queryKey: workspaceSettingsKey('features', owner),
    queryFn: ({ signal }: { signal: AbortSignal }) => workspaceSettingsApi.features(signal),
    staleTime: Infinity,
    retry: false,
  }
}
type FeatureSettingsDocument = SettingsDocument<FeatureSettingsValues> & {
  credentials_revision: number
  has_audit_secrets: Record<string, boolean>
}

export const workspaceSettingsApi = {
  load: async <T>(kind: SettingsKind, signal?: AbortSignal) =>
    (
      await apiRequest<SettingsDocument<T>>(
        'management',
        `/workspace/settings/${kind}`,
        { signal }
      )
    ).data,
  save: async <T>(revision: number, values: T) =>
    (
      await apiRequest<SettingsDocument<T>>(
        'management',
        '/workspace/settings/pages',
        {
          method: 'PATCH',
          revision,
          body: { values },
        }
      )
    ).data,
  features: async (signal?: AbortSignal) =>
    (await apiRequest<FeatureSettingsDocument>('management', '/workspace/settings/features', { signal })).data,
  saveFeatures: async (
    snapshot: FeatureSettingsDocument,
    values: FeatureSettingsValues,
    auditSecrets: Record<string, string | null>
  ) =>
    (await apiRequest<FeatureSettingsDocument>('management', '/workspace/settings/features', {
      method: 'PATCH',
      revision: snapshot.revision,
      body: { values, credentials_revision: snapshot.credentials_revision, audit_secrets: auditSecrets },
    })).data,
  visibility: async (audience: Audience, signal?: AbortSignal) => {
    const { data } = await apiRequest<unknown>(
      audience,
      '/workspace/visibility',
      { signal }
    )
    const parsed = workspaceVisibilitySchema.safeParse(data)
    if (!parsed.success)
      throw new ApiError(503, 'identity.unavailable', 'Invalid workspace visibility')
    return parsed.data
  },
  channelStatus: async (
    audience: Audience,
    window: ChannelStatusWindow,
    signal?: AbortSignal
  ) =>
    (
      await apiRequest<ChannelStatusSnapshot>(
        audience,
        `/channel-status?window=${encodeURIComponent(window)}`,
        { signal }
      )
    ).data,
}
