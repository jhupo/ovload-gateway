import { apiRequest } from './client'
import type { Page } from './types'

export type RetailBillingState =
  | 'held'
  | 'settled'
  | 'released'
  | 'reconciliation_required'
export type CustomerUsageOutcome = 'running' | 'succeeded' | 'failed' | 'cancelled' | 'incomplete'
export type CustomerUsageFilter = {
  from: string
  to: string
  api_key_id?: string
  public_model_id?: string
  group_id?: string
  sort?: string
  compact?: string
  transport?: string
  funding?: string
  outcome?: CustomerUsageOutcome
  billing_unit?: 'per_1m_tokens' | 'per_request' | 'per_image' | 'per_call' | 'per_audio_second' | 'mixed'
}
type TokenFacts = {
  input_tokens: number | null
  output_tokens: number | null
  cached_input_tokens: number | null
  cache_write_input_tokens: number | null
  reasoning_output_tokens: number | null
  total_tokens: number | null
}
type RetailCharge = {
  retail_charge_usd: string | null
  currency: 'USD'
  scale: 10
}
export type CustomerUsageBilling = {
  input_amount_display: string
  output_amount_display: string
  cache_read_amount_display: string
  cache_write_amount_display: string
  input_price_display: string
  output_price_display: string
  cache_read_price_display: string
  cache_write_price_display: string
  service_tier_display: string
  standard_amount_display: string
  multiplier_display: string
  long_context_billing_applied: boolean
}

export type CustomerUsageRecord = TokenFacts &
  RetailCharge & {
    request_id: string
    api_key_id: string
    public_model_id: string | null
    context?: Partial<
      Record<
        | 'key_name'
        | 'reasoning_effort'
        | 'endpoint'
        | 'ip'
        | 'user_agent'
        | 'host'
        | 'group_name'
        | 'transport'
        | 'funding',
        string | null
      >
    >
    operation: string
    outcome: CustomerUsageOutcome
    client_status_code: number | null
    started_at: string
    completed_at: string | null
    first_token_ms: number | null
    latency_ms: number | null
    retail_state: RetailBillingState | null
    billing?: CustomerUsageBilling | null
  }
export type CustomerUsageSummary = TokenFacts &
  RetailCharge & {
    cache_hit_bps?: number | null
    avg_latency_ms?: number | null
    requests: number
    succeeded: number
    failed: number
    cancelled: number
    incomplete: number
    running: number
    usage_reported_requests: number
    settled_requests: number
  }
export type CustomerUsageDay = {
  date: string
  bucket_start: string
  summary: CustomerUsageSummary
}

export type OverviewPeriod = {
  requests: number
  succeeded: number
  failed: number
  completed: number
  total: number | null
  input: number | null
  output: number | null
  cached: number | null
  settled: string
  latency_ms: number | null
  first_token_ms: number | null
}
export type CustomerOverview = {
  today: OverviewPeriod
  yesterday: OverviewPeriod
  lifetime: OverviewPeriod
  minute: Pick<OverviewPeriod, 'requests' | 'total'>
  keys: { total: number; enabled: number }
}
export function getCustomerOverview(signal?: AbortSignal) {
  return apiRequest<CustomerOverview>('customer', '/usage/overview', {
    signal,
  }).then(({ data }) => data)
}

function query(filter: CustomerUsageFilter) {
  const params = new URLSearchParams({ from: filter.from, to: filter.to })
  if (filter.api_key_id) params.set('api_key_id', filter.api_key_id)
  if (filter.public_model_id)
    params.set('public_model_id', filter.public_model_id)
  for (const key of [
    'group_id',
    'transport',
    'funding',
    'outcome',
    'billing_unit',
    'compact',
    'sort',
  ] as const) {
    if (filter[key]) params.set(key, filter[key])
  }
  return params
}

type NamedOption = { id: string; name: string }
export function getUsageOptions(
  from: string,
  to: string,
  signal?: AbortSignal
) {
  return apiRequest<{
    keys: NamedOption[]
    models: string[]
    groups: NamedOption[]
  }>('customer', '/usage/options?' + new URLSearchParams({ from, to }), {
    signal,
  }).then(({ data }) => data)
}

export async function listCustomerUsage(
  filter: CustomerUsageFilter,
  cursor?: string,
  limit = 50,
  signal?: AbortSignal
) {
  const params = query(filter)
  params.set('limit', String(limit))
  if (cursor) params.set('cursor', cursor)
  return apiRequest<Page<CustomerUsageRecord>>('customer', `/usage?${params}`, {
    signal,
  }).then(({ data }) => data)
}
export async function getCustomerUsage(id: string, signal?: AbortSignal) {
  return apiRequest<CustomerUsageRecord>(
    'customer',
    `/usage/${encodeURIComponent(id)}`,
    { signal }
  ).then(({ data }) => data)
}
export async function getCustomerUsageSummary(
  filter: CustomerUsageFilter,
  signal?: AbortSignal
) {
  return apiRequest<CustomerUsageSummary>(
    'customer',
    `/usage/summary?${query(filter)}`,
    { signal }
  ).then(({ data }) => data)
}
export async function getCustomerUsageTrend(
  filter: CustomerUsageFilter,
  signal?: AbortSignal,
  bucket: 'hour' | 'day' = 'day'
) {
  return apiRequest<{ items: CustomerUsageDay[] }>(
    'customer',
    `/usage/trend?${query(filter)}&bucket=${bucket}`,
    { signal }
  ).then(({ data }) => data.items)
}
export async function exportCustomerUsage(
  filter: CustomerUsageFilter,
  signal?: AbortSignal
) {
  return apiRequest<Blob>('customer', `/usage/export?${query(filter)}`, {
    signal,
    responseType: 'blob',
  }).then(({ data }) => data)
}
