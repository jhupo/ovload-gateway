import type {
  AuditDraft,
  ChannelMonitoringDraft,
  ReferralDraft,
} from './contracts/settings'
import { apiRequest } from './client'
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
export type WorkspaceVisibility = {
  securityAudit: boolean
  referral: boolean
  channelStatus: boolean
  lottery: boolean
}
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
export type ChannelStatusBucketDto = {
  bucket: string
  status: 'healthy' | 'degraded' | 'down' | 'paused' | 'empty'
  availability: number | null
  cacheRate: number | null
  firstTokenMs: number | null
  requests: number
}
export type ChannelStatusGroupDto = {
  id: string
  name: string
  enabled: boolean
  providerCounts: Record<string, number>
  health: 'healthy' | 'warning' | 'critical' | 'paused' | 'empty' | 'insufficient'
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

export const workspaceSettingsApi = {
  load: async <T>(kind: SettingsKind, signal?: AbortSignal) =>
    (
      await apiRequest<SettingsDocument<T>>(
        'management',
        `/workspace/settings/${kind}`,
        { signal }
      )
    ).data,
  save: async <T>(kind: SettingsKind, revision: number, values: T) =>
    (
      await apiRequest<SettingsDocument<T>>(
        'management',
        `/workspace/settings/${kind}`,
        {
          method: 'PATCH',
          revision,
          body: { values },
        }
      )
    ).data,
  visibility: async (signal?: AbortSignal) =>
    (
      await apiRequest<WorkspaceVisibility>(
        'customer',
        '/workspace/visibility',
        { public: true, signal }
      )
    ).data,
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
