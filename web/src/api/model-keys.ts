import { queryOptions } from '@tanstack/react-query'
import { apiRequest } from './client'

export type ModelKey = {
  id: string
  tenant_id: string
  user_id: string
  group_id: string
  billing_source: 'wallet' | 'subscription' | 'unconfirmed'
  subscription_id: string | null
  subscription_name?: string | null
  name: string
  prefix: string
  secret?: string | null
  enabled: boolean
  limits: { max_concurrency: number; requests_per_minute: number }
  expires_at: string | null
  revoked_at: string | null
  revision: number
  created_at: string
  updated_at: string
}
export type ModelKeyGroup = { id: string; name: string }
export type ListedModelKey = ModelKey & {
  label: string | null
  group_name: string | null
  group_platform: string | null
  retail_multiplier_bps: number | null
  today_usd: string
  lifetime_usd: string
}
export type ModelKeyInput = Pick<
  ModelKey, 'name' | 'limits' | 'expires_at' | 'subscription_id'
> & { billing_source: 'wallet' | 'subscription' }
type ModelKeyUpdate = Omit<ModelKeyInput, 'billing_source' | 'subscription_id'> &
  Partial<Pick<ModelKeyInput, 'billing_source' | 'subscription_id'>> & { enabled: boolean }
export type IssuedModelKey = {
  key: ModelKey
  secret: string | null
  secret_disclosed: boolean
  replayed: boolean
}

export const modelKeyGroupsKey = ['model-key-groups'] as const

export function modelKeyGroupsQuery(sessionId: string | undefined) {
  return queryOptions({
    queryKey: [...modelKeyGroupsKey, sessionId],
    queryFn: ({ signal }) => modelKeys.groups(signal),
    enabled: !!sessionId,
    retry: false,
  })
}

export function effectiveKeyGroups(tenant: string, user: string, signal?: AbortSignal) {
  const query = new URLSearchParams({ tenant_id: tenant, user_id: user })
  return apiRequest<{ items: ModelKeyGroup[] }>('management', `/api-key-groups?${query}`, { signal })
    .then(({ data }) => data.items)
}

export function grantKeyGroup(tenant: string, user: string, group: string, reason: string) {
  const query = new URLSearchParams({ tenant_id: tenant })
  return apiRequest<void>('management', `/users/${encodeURIComponent(user)}/group-grants?${query}`, {
    method: 'POST', body: { group_id: group, reason },
  })
}

export function revokeKeyGroup(tenant: string, user: string, group: string, reason: string) {
  const query = new URLSearchParams({ tenant_id: tenant })
  return apiRequest<void>(
    'management',
    `/users/${encodeURIComponent(user)}/group-grants/${encodeURIComponent(group)}?${query}`,
    { method: 'DELETE', body: { reason } }
  )
}

export const modelKeys = {
  list: (params: URLSearchParams, signal?: AbortSignal) =>
    apiRequest<{ items: ListedModelKey[]; total: number; page: number }>(
      'customer', `/api-keys?${params}`, { signal }
    ).then(({ data }) => data),
  groups: (signal?: AbortSignal) =>
    apiRequest<{ items: ModelKeyGroup[] }>('customer', '/api-key-groups', {
      signal,
    }).then(({ data }) => data.items),
  create: (
    input: ModelKeyInput & { group_id: string },
    idempotencyKey: string
  ) =>
    apiRequest<IssuedModelKey>('customer', '/api-keys', {
      method: 'POST',
      body: input,
      idempotencyKey,
    }).then(({ data }) => data),
  update: (record: ModelKey, input: ModelKeyUpdate) =>
    apiRequest<ModelKey>(
      'customer',
      `/api-keys/${encodeURIComponent(record.id)}`,
      { method: 'PATCH', body: input, revision: record.revision }
    ).then(({ data }) => data),
  revoke: (record: ModelKey) =>
    apiRequest<ModelKey>(
      'customer',
      `/api-keys/${encodeURIComponent(record.id)}/revoke`,
      { method: 'POST', body: {}, revision: record.revision }
    ).then(({ data }) => data),
  rotate: (record: ModelKey, idempotencyKey: string) =>
    apiRequest<IssuedModelKey>(
      'customer',
      `/api-keys/${encodeURIComponent(record.id)}/rotate`,
      { method: 'POST', body: {}, revision: record.revision, idempotencyKey }
    ).then(({ data }) => data),
}
