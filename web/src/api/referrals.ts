import { queryOptions } from '@tanstack/react-query'
import type { z } from 'zod'
import { apiRequest } from './client'
import { ApiError } from './errors'
import { assertSessionOwner } from './session-port'
import {
  referralHistorySchemas,
  referralSummarySchema,
  referralTransferReceipt,
  type ReferralCursor,
  type ReferralHistoryKind,
  type ReferralRebateStatus,
} from './contracts/engagement'

function decode<T>(schema: z.ZodType<T>, data: unknown) {
  const result = schema.safeParse(data)
  if (!result.success) throw new ApiError(503, 'identity.unavailable', 'Invalid referral response')
  return result.data
}

export const referralKeys = {
  summary: (sessionId: string | undefined) => ['customer-referrals', sessionId, 'summary'],
  history: (sessionId: string | undefined, kind: ReferralHistoryKind) => ['customer-referrals', sessionId, 'history', kind],
}

export function referralSummaryQuery(sessionId: string | undefined) {
  return queryOptions({
    queryKey: referralKeys.summary(sessionId),
    staleTime: 15_000,
    queryFn: async ({ signal }) => {
      assertSessionOwner(sessionId)
      const { data } = await apiRequest<unknown>('customer', '/referrals/summary', { signal })
      return decode(referralSummarySchema, data)
    },
    enabled: !!sessionId,
  })
}

export async function readReferralHistory<K extends ReferralHistoryKind>({
  sessionId, kind, search, status, cursor, pageSize, signal,
}: {
  sessionId: string | undefined
  kind: K
  search: string
  status?: ReferralRebateStatus
  pageSize: number
  cursor?: ReferralCursor
  signal?: AbortSignal
}) {
  assertSessionOwner(sessionId)
  const params = new URLSearchParams({ limit: String(pageSize) })
  if (search) params.set('q', search)
  if (status) params.set('status', status)
  if (cursor) {
    params.set('before', cursor.createdAt)
    params.set('before_id', cursor.id)
  }
  const { data } = await apiRequest<unknown>('customer', `/referrals/history/${kind}?${params}`, { signal })
  return decode(referralHistorySchemas[kind], data)
}

export async function transferReferral(key: string) {
  const { data } = await apiRequest<unknown>('customer', '/engagement', {
    method: 'POST',
    body: { op: 'transfer_referral', key },
  })
  return decode(referralTransferReceipt, data)
}
