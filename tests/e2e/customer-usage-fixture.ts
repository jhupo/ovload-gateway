import type { Page } from '../../web/node_modules/@playwright/test'
import type {
  CustomerOverview,
  CustomerUsageRecord,
  CustomerUsageSummary,
} from '../../web/src/api/customer-usage'
import type { WalletBalance } from '../../web/src/api/wallet'

const to = '2026-12-10T18:00:00Z'
const newest = Date.parse(to) - 60_000
const models = ['gpt-fixture', 'gemini-fixture'] as const

export const usageRecords = Array.from({ length: 12 }, (_, index): CustomerUsageRecord => ({
  request_id: `request-fixture-${index + 1}`,
  api_key_id: 'fixture-key',
  public_model_id: models[index % models.length],
  context: {
    key_name: 'Fixture API key',
    reasoning_effort: 'high',
    endpoint: '/v1/responses',
    group_name: 'Fixture group',
    transport: 'http_sse',
    funding: 'wallet',
  },
  outcome: 'succeeded',
  operation: 'responses',
  client_status_code: 200,
  started_at: new Date(newest - index * 60_000).toISOString(),
  completed_at: new Date(newest - index * 60_000 + 1_000).toISOString(),
  input_tokens: 80,
  output_tokens: 20,
  cached_input_tokens: 10,
  cache_write_input_tokens: 0,
  reasoning_output_tokens: 5,
  total_tokens: 100,
  first_token_ms: 250,
  latency_ms: 1000,
  retail_charge_usd: '0.0120000000',
  retail_state: 'settled',
  currency: 'USD',
  scale: 10,
}))

function usageSummary(records: CustomerUsageRecord[]): CustomerUsageSummary {
  const requests = records.length
  return {
    requests,
    succeeded: requests,
    failed: 0,
    cancelled: 0,
    incomplete: 0,
    running: 0,
    usage_reported_requests: requests,
    settled_requests: requests,
    input_tokens: requests * 80,
    output_tokens: requests * 20,
    cached_input_tokens: requests * 10,
    cache_write_input_tokens: 0,
    reasoning_output_tokens: requests * 5,
    total_tokens: requests * 100,
    avg_latency_ms: requests ? 1_000 : null,
    retail_charge_usd: (requests * 0.012).toFixed(10),
    currency: 'USD',
    scale: 10,
  }
}

export async function mockCustomerWallet(page: Page) {
  const balance: WalletBalance = {
    tenant_id: 'fixture-tenant',
    currency: 'USD',
    scale: 10,
    settled_usd: '50.0000000000',
    held_usd: '10.0000000000',
    available_usd: '40.0000000000',
  }
  await page.route('**/api/v1/billing/balance', (route) => route.fulfill({ json: balance }))
}

export async function mockCustomerUsage(page: Page) {
  await page.clock.setFixedTime(new Date(to))
  await mockCustomerWallet(page)

  const overviewPeriod = {
    requests: usageRecords.length,
    completed: usageRecords.length,
    succeeded: usageRecords.length,
    failed: 0,
    total: 1200,
    input: 960,
    output: 240,
    cached: 120,
    settled: '0.1440000000',
    latency_ms: 1_000,
    first_token_ms: 250,
  }
  const overview: CustomerOverview = {
    today: overviewPeriod,
    yesterday: { ...overviewPeriod, requests: 10, total: 1000 },
    lifetime: overviewPeriod,
    minute: { requests: 2, total: 200 },
    keys: { total: 1, enabled: 1 },
  }

  const listQueries: URLSearchParams[] = []
  const trendQueries: URLSearchParams[] = []
  const summaryQueries: URLSearchParams[] = []
  const detailRequests: string[] = []
  function filteredRecords(params: URLSearchParams) {
    const model = params.get('public_model_id')
    return usageRecords.filter((record) =>
      (!model || record.public_model_id === model) &&
      Date.parse(record.started_at) >= Date.parse(params.get('from') ?? to) &&
      Date.parse(record.started_at) <= Date.parse(params.get('to') ?? to)
    )
  }

  await page.route('**/api/v1/usage/overview', (route) => route.fulfill({ json: overview }))
  await page.route('**/api/v1/usage/options?*', (route) => route.fulfill({
    json: { keys: [{ id: 'fixture-key', name: 'Fixture API key' }], models, groups: [] },
  }))
  await page.route('**/api/v1/usage?*', (route) => {
    const params = new URL(route.request().url()).searchParams
    listQueries.push(params)
    const offset = Number(params.get('cursor') ?? 0)
    const end = offset + Number(params.get('limit') ?? 50)
    const records = filteredRecords(params)
    return route.fulfill({
      json: { items: records.slice(offset, end), next_cursor: end < records.length ? String(end) : null },
    })
  })
  await page.route('**/api/v1/usage/summary?*', (route) => {
    const params = new URL(route.request().url()).searchParams
    summaryQueries.push(params)
    return route.fulfill({ json: usageSummary(filteredRecords(params)) })
  })
  await page.route('**/api/v1/usage/trend?*', (route) => {
    const params = new URL(route.request().url()).searchParams
    trendQueries.push(params)
    const hourly = params.get('bucket') === 'hour'
    const buckets = new Map<string, CustomerUsageRecord[]>()
    for (const record of filteredRecords(params)) {
      const instant = Date.parse(record.started_at)
      const date = new Date(instant + 8 * 3_600_000).toISOString().slice(0, 10)
      const key = hourly ? new Date(Math.floor(instant / 3_600_000) * 3_600_000).toISOString() : date
      buckets.set(key, [...(buckets.get(key) ?? []), record])
    }
    return route.fulfill({ json: { items: [...buckets].map(([key, records]) => ({
      date: hourly ? new Date(Date.parse(key) + 8 * 3_600_000).toISOString().slice(0, 10) : key,
      bucket_start: hourly ? key : new Date(Date.parse(key) - 8 * 3_600_000).toISOString(),
      summary: usageSummary(records),
    })) } })
  })
  await page.route('**/api/v1/usage/request-fixture-*', (route) => {
    const id = new URL(route.request().url()).pathname.split('/').at(-1)
    const record = usageRecords.find((item) => item.request_id === id)
    if (!record) return route.fulfill({ status: 404, json: {} })
    detailRequests.push(record.request_id)
    return route.fulfill({ json: record })
  })

  return { listQueries, summaryQueries, trendQueries, detailRequests }
}
