import i18n from '@/i18n'
import { apiRequest } from './client'
import {
  commercePageSchemas,
  commercePlansSchema,
  type CommercePage,
  type CommerceScope,
} from './contracts/commerce'
import { assertSessionOwner, sessionPort } from './session-port'
import type { Audience } from './types'

export function commercePageKey<S extends CommerceScope>(audience: Audience, sessionId: string | undefined, scope: S) {
  return ['engagement', audience, sessionId, 'page', scope] as const
}

export function commercePlansKey(audience: Audience, sessionId: string | undefined) {
  return ['engagement', audience, sessionId, 'commerce-plans'] as const
}

export type CommerceFilters = Partial<Record<
  'search' | 'status' | 'type' | 'plan' | 'method' | 'from' | 'to' | 'email',
  string
>>

type CommercePageRequest<S extends CommerceScope> = {
  audience: Audience
  sessionId: string | undefined
  scope: S
  params: URLSearchParams
}

export async function readCommercePage<S extends CommerceScope>(
  { audience, sessionId, scope, params }: CommercePageRequest<S>,
  signal?: AbortSignal
): Promise<CommercePage<S>> {
  assertSessionOwner(sessionId)
  const { data } = await apiRequest<unknown>(audience, `/commerce/${scope}?${params}`, { signal })
  return commercePageSchemas[scope].parse(data)
}

export async function readCommercePlans(audience: Audience, signal: AbortSignal) {
  const { data } = await apiRequest<unknown>(audience, '/engagement/commerce-plans', { signal })
  return commercePlansSchema.parse(data)
}

export async function exportCommercePages<S extends CommerceScope, T>(
  request: CommercePageRequest<S>,
  rows: (page: CommercePage<S>) => readonly T[],
  signal: AbortSignal
) {
  const result: T[] = []
  const params = new URLSearchParams(request.params)
  const size = 200
  const limit = 10_000
  params.set('size', String(size))
  const checkSession = () => {
    signal.throwIfAborted()
    if (!request.sessionId || sessionPort().getSession()?.id !== request.sessionId)
      throw new Error(i18n.t('auth.error'))
  }
  for (let page = 1; page <= limit / size; page++) {
    checkSession()
    params.set('page', String(page))
    const data = await readCommercePage({ ...request, params }, signal)
    checkSession()
    if (data.total > limit) throw new Error(i18n.t('usage.exportTooLarge'))
    result.push(...rows(data))
    if (page * size >= data.total) return result
  }
  throw new Error(i18n.t('usage.exportTooLarge'))
}
