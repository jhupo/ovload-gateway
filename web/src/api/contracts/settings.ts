import { z } from 'zod'

export const degradedActions = ['deprioritize', 'cooldown', 'tag_only'] as const
export type DegradedAccountAction = (typeof degradedActions)[number]
export const qualityProbeSchema = z.object({
  enabled: z.boolean(),
  intervalHours: z.number().int().min(1).max(168),
  degradedAction: z.enum(degradedActions),
  providerModels: z.record(z.string(), z.string().min(1)),
})
export type QualityProbeSettings = z.infer<typeof qualityProbeSchema>

/** Wire types shared by settings API adapters and feature state. */
export type AuditNode = {
  id: string
  name: string
  baseUrl: string
  model: string
  enabled: boolean
  proxyId: string
}

export type AuditRule = {
  id: string
  name: string
  enabled: boolean
  instructions: string
  trueCriteria: string
  falseCriteria: string
  flagThreshold: string
  hitThreshold: string
}

export type AuditDraft = {
  version: 2
  shared: {
    endpoints: AuditNode[]
    groupIds: string[]
    recordNonHits: boolean
    hitRetentionDays: string
    keywordMode: 'keyword_only' | 'keyword_and_api' | 'api_only'
    keywords: string
  }
  prompt: AuditStage
  content: AuditStage & {
    delivery: 'buffered' | 'observe'
  }
}

export type AuditStage = {
  enabled: boolean
  rules: AuditRule[]
  mode: 'observe' | 'block'
  emailOnHit: boolean
  autoBan: boolean
  failureAction: 'block' | 'allow'
  blockMessage: string
  banThreshold: string
  violationHours: string
}

export type ReferralOverride = {
  userId: string
  invitationCode: string
  rate: string
}

export type ReferralDraft = {
  enabled: boolean
  rate: string
  freezeHours: string
  eligibilityDays: string
  cap: string
  overrides: ReferralOverride[]
}

export type ChannelMonitoringDraft = {
  version: 1
  thresholds: {
    samples: string
    errorWarning: string
    errorCritical: string
    ttftTarget: string
    ttftWarning: string
    ttftCritical: string
    cacheWarning: string
    cacheCritical: string
  }
  groupIds: string[]
  ignoredErrors: string[]
}
