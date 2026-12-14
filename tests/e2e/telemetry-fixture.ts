import type { Page } from '../../web/node_modules/@playwright/test'
import type { ActiveRequest, MonitoringSnapshot, SystemLog } from '../../web/src/api/monitoring'
import type { Analytics, DashboardSummary, ObservationTrend, TrendKind, UsageSummary } from '../../web/src/api/observability'
import { matchApi, mockManagementDirectory, observedAt, platformReply } from './management-directory-fixture'

const analytics: Analytics = {
  coverageStart: observedAt, coverageStartDisplay: '08:00 UTC',
  coverageEnd: observedAt, coverageEndDisplay: '12:00 UTC',
  generatedAt: observedAt, generatedAtDisplay: '12:00 UTC', lagSeconds: 0,
  state: 'ready', percentilesApproximate: false,
}

function points(wide: boolean): ObservationTrend['points'] {
  return [1, 3, 2, 5].map((value, index) => {
    const base = (wide ? 8 - value + index : value) * 123
    return {
      bucket: new Date(Date.parse(observedAt) + index * 3600000).toISOString(),
      label: `${8 + index}:00`,
      requestsValue: base, inputTokensValue: base * 7, outputTokensValue: base * 3,
      cachedInputTokensValue: base * 4, cacheWriteInputTokensValue: base * 2,
      cacheHitRateValue: 20 + value, tokensValue: base * 10,
      errorsValue: value, latencyValue: base / 2, successRateValue: 95 + index,
      firstTokenP95Ms: base / 3, latencyP95Ms: base, outputThroughputP50: 10 + value,
    }
  })
}

function wideRange(params: URLSearchParams) {
  return ['7d', '30d'].includes(params.get('period') ?? '') ||
    Date.parse(params.get('endTime') ?? '') - Date.parse(params.get('startTime') ?? '') >= 604800000
}

function summary(wide: boolean): DashboardSummary {
  const traffic = wide ? '8,405' : '1,205'
  return {
    analytics, asOf: '2026-12-10T12:00:00Z', asOfDisplay: '12:00 UTC',
    cards: {
      users: { newUsers: wide ? 84 : 42, totalUsers: 654 },
      credentials: { total: '12', totalValue: 12, available: '10', unavailable: '2' },
      traffic: { todayRequests: traffic, todayRequestsValue: wide ? 8405 : 1205, totalRequests: '42,000' },
      tokens: { todayTokens: wide ? '8.4M' : '1.2M', todayTokensValue: wide ? 8400000 : 1200000, totalTokens: '42.0M', totalBillingAmountUsd: '$89.00' },
      cache: { todayHitRate: '30%', todayHitRateValue: 30, totalHitRate: '32%', totalCachedInputTokens: '12.0M', averageFirstTokenLatencyMs: '145 ms' },
    },
    trend: { analytics, kind: 'usage', points: points(wide) },
    healthTimeline: {
      status: 'healthy', reliabilityDisplay: '98.75%', successRequests: 1190,
      failedRequests: 15, cancelledRequests: 0, incompleteRequests: 0, callerErrorRequests: 0, points: [],
    },
    poolSummary: { total: 12, normal: 10, quotaExhausted: 1, rateLimited: 1, disabled: 0, error: 0 },
    capacityInfo: { maxConcurrentPerAccount: 16, totalSlots: 120, usedSlots: 13, availableSlots: 107 },
  }
}

function usage(wide: boolean): UsageSummary {
  const count = wide ? 400 : 100
  return {
    analytics, totalRequests: String(count), inputTokens: '9000', outputTokens: '1000',
    cachedInputTokens: '1000', cacheWriteInputTokens: '100', totalTokens: '10000',
    retailChargeUsd: '15.30', averageFirstTokenMs: '145 ms', averageFirstTokenMsValue: 145,
    averageLatencyMs: '240 ms', averageLatencyMsValue: 240,
    logicalRequests: { requestCount: count, successCount: count - 5, failureCount: 5, cancelledCount: 0, incompleteCount: 0, callerErrorCount: 0 },
    attempts: {
      attemptCount: count, failureCount: 5, rateLimitedCount: 0,
      costs: [], costCoverage: { known: count, partial: 0, unknown: 0, notBillable: 0 },
    },
  }
}

const active: ActiveRequest[] = ['mei.chen', 'rui.li', 'leo.zhao', 'ivy.wang', 'kai.liu', 'ava.sun'].map((user, index) => ({
  id: `request-${index + 1}`, user, provider: index === 5 ? 'xai' : 'openai',
  concurrent: 1 + index, limit: 12, status: index % 2 ? 'queued' : 'processing',
}))

export async function mockTelemetry(page: Page, locale: 'en' | 'zh' = 'en') {
  await mockManagementDirectory(page, locale)
  const query = (url: string) => new URL(url).searchParams
  await page.route(matchApi('/api/admin/dashboard/summary'), route => platformReply(route, summary(wideRange(query(route.request().url())))))
  await page.route(matchApi('/api/admin/dashboard/trend'), route => {
    const params = query(route.request().url())
    const kind = (params.get('kind') ?? 'usage') as TrendKind
    return platformReply(route, { analytics, kind, points: points(wideRange(params)) } satisfies ObservationTrend)
  })
  await page.route(matchApi('/api/admin/usage/records/summary'), route => platformReply(route, usage(wideRange(query(route.request().url())))))
  await page.route(matchApi('/api/admin/operations/errors'), route => platformReply(route, { items: [], currentPage: 1, pageSize: 10, total: 0 }))

  const snapshots: URLSearchParams[] = []
  await page.route(matchApi('/api/admin/v1/monitoring'), route => {
    const params = query(route.request().url())
    snapshots.push(params)
    const provider = params.get('provider')
    const group = params.get('group_id')
    const rows = active.filter((row) => (!provider || row.provider === provider) && (!group || group !== 'group-5' || row.provider === 'xai'))
    const activePage = Number(params.get('active_page') ?? 1)
    const pageSize = Number(params.get('active_page_size') ?? 10)
    return route.fulfill({ json: {
      from: params.get('from')!, to: params.get('to')!,
      points: points(false).map(point => ({
        bucket: point.bucket, seconds: 60, requests: point.requestsValue,
        succeeded: point.requestsValue - point.errorsValue, failed: point.errorsValue,
        tokens: point.tokensValue, latencyMs: point.latencyValue, firstTokenMs: 145,
        latencySamples: point.requestsValue, firstTokenSamples: point.requestsValue,
      })),
      activeSummary: { total: rows.length, users: rows.length, threads: rows.reduce((sum, row) => sum + row.concurrent, 0), page: activePage },
      active: rows.slice((activePage - 1) * pageSize, activePage * pageSize),
    } satisfies MonitoringSnapshot })
  })
  await page.route(matchApi('/api/admin/v1/monitoring/resources'), route => route.fulfill({ json: {
    database: { size: 14, idle: 8, max: 32 },
    redis: { connected: 8, blocked: 0, max: 20 },
    process: {
      sampledAt: observedAt, cpuPercent: 25, cpuCores: 8, loadAvg: [0.4, 0.6, 0.7],
      memory: { total: 17179869184, used: 4294967296 },
      jobs: { total: 4, running: 1, failed: 0, items: [] },
      logs: { queued: 0, written: 42, dropped: 0, writeFailures: 0 },
    },
  } }))
  const logs: SystemLog[] = ['WARN', 'ERROR', 'INFO'].map((level, index) => ({
    id: `log-${index}`, occurredAt: observedAt, level, component: 'gateway',
    message: ['Upstream retry scheduled', 'Request ended', 'Refresh complete'][index],
    requestId: null, provider: null, accountId: null, fields: {},
  }))
  await page.route(matchApi('/api/admin/v1/monitoring/logs'), route => {
    const params = query(route.request().url())
    const level = params.get('level')
    const search = params.get('search')?.toLowerCase() ?? ''
    const items = logs.filter(row => (!level || row.level === level.toUpperCase()) && row.message.toLowerCase().includes(search))
    return route.fulfill({ json: { items, total: items.length } })
  })
  await page.route(matchApi('/api/admin/v1/monitoring/logs/config'), route =>
    route.fulfill({ json: { enabled: true, level: 'info', retentionDays: 7, revision: 1 } }))
  return { snapshots }
}
