export const quotaPeriods = ['daily', 'weekly', 'monthly'] as const
export type QuotaPeriod = (typeof quotaPeriods)[number]
export type SubscriptionStatus = 'active' | 'scheduled' | 'expired' | 'revoked'
export type UserSubscription = {
  id: string
  displayId: number
  plan: string
  priceCents: number
  startsAt: string
  expiresAt: string
  revoked: boolean
  quotas: Record<
    QuotaPeriod,
    { limitMicros: number | null; usedMicros: number }
  >
}

export function personalSubscriptionStatus(
  record: UserSubscription,
  now = Date.now()
): SubscriptionStatus {
  if (record.revoked) return 'revoked'
  if (Date.parse(record.expiresAt) <= now) return 'expired'
  return Date.parse(record.startsAt) > now ? 'scheduled' : 'active'
}

export function quotaState(quota: UserSubscription['quotas'][QuotaPeriod]) {
  if (quota.limitMicros === null)
    return { percent: null, remainingMicros: null, exhausted: false }
  return {
    percent:
      quota.limitMicros === 0
        ? 100
        : Math.min(
            100,
            Math.max(0, (quota.usedMicros / quota.limitMicros) * 100)
          ),
    remainingMicros: Math.max(0, quota.limitMicros - quota.usedMicros),
    exhausted: quota.usedMicros >= quota.limitMicros,
  }
}
