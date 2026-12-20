import type { Page, Route } from '../../web/node_modules/@playwright/test'
import type { AccountGroup } from '../../web/src/api/account-groups'
import type { CustomerSummary } from '../../web/src/api/customers'
import type { UpstreamAccount } from '../../web/src/api/upstream-accounts'
import { mockWorkspaceSession } from './workspace-fixture'

export const observedAt = '2026-12-10T08:00:00Z'
const platform = '/api/admin'
const management = '/api/admin/v1'

export function platformReply(route: Route, data: unknown) {
  return route.fulfill({ json: { code: 200, data } })
}

export function matchApi(path: string) {
  return (url: URL) => url.pathname === path
}

function pageBounds(params: URLSearchParams, sizeName = 'pageSize') {
  const page = Number(params.get('page') ?? 1)
  const pageSize = Number(params.get(sizeName) ?? 10)
  return { page, pageSize, start: (page - 1) * pageSize }
}

function numberPage<T>(items: T[], params: URLSearchParams) {
  const { page, pageSize, start } = pageBounds(params)
  return {
    items: items.slice(start, start + pageSize),
    page: { page, pageSize, total: items.length, totalPages: Math.ceil(items.length / pageSize) },
  }
}

function fixtureId(n: number) {
  return `a67fbcdc-5112-4a9e-96e1-${String(n).padStart(12, '0')}`
}

function group(id: string, name: string, fields: Partial<AccountGroup> = {}): AccountGroup {
  return {
    id, name, description: null, color: '#2563eb', enabled: true,
    platform: 'openai', visibility: 'public', allowImageGeneration: false, fastMode: 'default',
    retailMultiplierBps: 10000, modelRoutes: null,
    controls: { allowLive: false, requestsPerMinute: 200, userOverrides: {} },
    pricing: { peak: null, modelPrices: {} },
    memberCount: 0, providerCounts: {}, clientKeyCount: 0,
    accountSummary: { available: 0, limited: 0, total: 0 },
    capacity: { usedSlots: 0, totalSlots: 0 },
    usage: { yesterdayUsd: '0.275', todayUsd: '1.2430', retainedTotalUsd: '135.1230' },
    createdAt: observedAt, updatedAt: observedAt,
    ...fields,
  }
}

const groups = [
  group('group-1', 'OpenAI Standard', {
    memberCount: 1, clientKeyCount: 1, providerCounts: { openai: 1 },
    accountSummary: { available: 1, limited: 0, total: 1 },
    capacity: { usedSlots: 1, totalSlots: 16 },
    modelRoutes: { 'public-model': 'gpt-5.1' },
    pricing: { peak: null, modelPrices: { 'gpt-5.1': { input: '1.25' } } },
    controls: { allowLive: false, requestsPerMinute: 200, userOverrides: { [`${fixtureId(1001)}/1001`]: { multiplierBps: 7500, requestsPerMinute: 180 } } },
  }),
  group('group-2', 'Codex Team'),
  group('group-3', 'Antigravity Studio', { platform: 'gemini' }),
  group('group-4', 'Grok API', { platform: 'xai' }),
  group('group-5', 'Staging', { platform: null }),
  group('group-6', 'Codex Team 3'),
  ...Array.from({ length: 7 }, (_, index) => group(`group-${index + 7}`, `Routing group ${index + 7}`)),
  group('group-14', 'Retired group', { enabled: false }),
]

function account(id: string, name: string, fields: Partial<UpstreamAccount> = {}): UpstreamAccount {
  return {
    id, name, email: `${name.toLowerCase().replace(/ /g, '.')}@example.com`, configRevision: 1,
    provider: 'openai', enabled: true, status: 'normal', authenticationKind: 'oauth',
    hasRefreshToken: true, notes: '', groups: [], outboundProxyId: null, outboundProxyEndpoint: null,
    concurrencyLimit: 10, capacity: { usedSlots: 0, totalSlots: 10 }, weight: 1,
    modelAccess: { mode: 'all', models: [] }, planType: 'pro', planTypeDisplay: 'Pro',
    errorReason: null, errorMessage: null, accessTokenExpiresAt: null, addedAt: observedAt, updatedAt: observedAt,
    capabilities: { quota: true, quotaRefresh: false, profile: false, subscription: false, avatar: false, resetCredits: false, consumeResetCredit: false },
    quota: { refreshedAt: null, refreshedAtRelative: null, credits: null, windows: [] },
    usage: {
      requestCount: 0, inputTokens: 0, outputTokens: 0, cachedInputTokens: 0,
      reasoningOutputTokens: 0, cacheWriteInputTokens: 0, totalTokens: 0,
      lastUsedAt: null, lastUsedAtRelative: null, costEstimateStatus: 'not_billable', costs: [], models: [],
    },
    ...fields,
  }
}

function quotaWindows() {
  return [
    { key: 'primary', labelDisplay: '5 小时额度', role: 'primary', windowSeconds: 18000, usedPercent: 24, resetAtDisplay: '2026-12-10 13:00' },
    { key: 'secondary', labelDisplay: '周额度', role: 'secondary', windowSeconds: 604800, usedPercent: 42, resetAtDisplay: '2026-12-17 08:00' },
  ] satisfies UpstreamAccount['quota']['windows']
}

export async function mockManagementDirectory(page: Page, locale: 'zh' | 'en' = 'en') {
  await mockWorkspaceSession(page, 'management', [
    'identity.users.read', 'identity.users.manage', 'billing.read', 'billing.manage',
    'provider_accounts.read', 'provider_accounts.manage', 'usage.read', 'security.settings.manage',
  ], locale)
  await page.route(matchApi('/api/v1/site-settings'), route => route.fulfill({ json: {
    name: 'Ovload Gateway', subtitle: '', timezone: 'UTC', support: '', endpoint: '',
    revision: 1, logo_url: null, logo_width: null, logo_height: null, updated_at: observedAt,
  } }))

  const names = ['lin.zhou', 'mia.chen', 'nina.li', 'jack.wu', 'emily.sun', 'ava.liu', 'riley.lin', 'sophia.chen', 'mia.wang', 'liam.wu', 'kai.huang']
  const users = Array.from({ length: 24 }, (_, index): CustomerSummary => {
    const name = names[index] ?? `customer.${index + 1}`
    return {
      id: String(1001 + index), displayId: 1001 + index, tenant_id: fixtureId(index + 1001), display_name: name,
      email: `${name}@example.com`, role: 'user', status: index === 2 ? 'suspended' : 'active',
      revision: 1, notes: '', max_concurrency: 5, requests_per_minute: 60,
      balance_usd: '39.12', created_at: observedAt, updated_at: observedAt,
      last_active_at: observedAt, last_called_at: observedAt,
    }
  })
  await page.route(matchApi(`${management}/users`), route => {
    const params = new URL(route.request().url()).searchParams
    const { page, pageSize, start } = pageBounds(params, 'page_size')
    const search = params.get('query')?.toLowerCase() ?? ''
    const status = params.get('status')?.split(',')
    const items = users.filter(({ id, displayId, email, display_name, status: state }) =>
      (/^#?\d+$/.test(search)
        ? String(displayId) === search.replace(/^#/, '')
        : [id, email, display_name].some((value) => value.toLowerCase().includes(search))) &&
      (!status || status.includes(state)))
    if (params.get('order') === 'desc') items.reverse()
    return route.fulfill({ json: { items: items.slice(start, start + pageSize), total: items.length, page, page_size: pageSize } })
  })
  await page.route(url => /^\/api\/admin\/v1\/users\/\d+$/.test(url.pathname), route => {
    const person = users.find(({ id }) => id === new URL(route.request().url()).pathname.split('/').at(-1))
    if (!person) return route.fulfill({ status: 404, json: { error: { code: 'identity.not_found' } } })
    return route.fulfill({ headers: { ETag: '"1"' }, json: {
      ...person, email_verified_at: observedAt, customer_max_concurrency: person.max_concurrency,
      customer_requests_per_minute: person.requests_per_minute,
    } })
  })
  await page.route(url => /^\/api\/admin\/v1\/billing\/wallets\/[^/]+(?:\/credits)?$/.test(url.pathname), route => {
    const [, , , , , , tenantId, action] = new URL(route.request().url()).pathname.split('/')
    const money = { tenant_id: tenantId, currency: 'USD', scale: 10, settled_usd: '39.12', held_usd: '0', available_usd: '39.12' }
    if (!action) return route.fulfill({ json: money })
    const items = tenantId === users[0].tenant_id ? [1, 2, 3].map((id) => ({
      ledger_entry_id: fixtureId(id), principal_id: fixtureId(0), kind: 'admin', tenant_id: tenantId,
      amount_usd: '12.50', reason: `Fixture credit ${id}`, created_at: observedAt,
    })) : []
    return route.fulfill({ json: { items, next_cursor: null, currency: 'USD', scale: 10, total_credited_usd: items.length ? '37.50' : '0' } })
  })

  const accounts = [
    account('account-1', 'Alice', {
      groups: [groups[0], groups[1], groups[5], ...groups.slice(6, 9)],
      capabilities: { quota: true, quotaRefresh: false, profile: false, subscription: false, avatar: false, resetCredits: true, consumeResetCredit: false },
      quota: { refreshedAt: observedAt, refreshedAtRelative: { kind: 'just_now' }, credits: null, windows: quotaWindows() },
    }),
    account('account-2', 'Bob'),
    account('account-3', 'Grok Service', { provider: 'xai' }),
    account('account-4', 'Frank', { provider: 'openai_api', authenticationKind: 'api_key', hasRefreshToken: false }),
    ...Array.from({ length: 8 }, (_, index) => account(`account-${index + 5}`, `Upstream ${index + 5}`)),
  ]
  const commands: Array<{ path: string; body: Record<string, unknown> }> = []
  let revision = 1
  await page.route(matchApi(`${platform}/accounts`), route => {
    const params = new URL(route.request().url()).searchParams
    const search = params.get('search')?.toLowerCase() ?? ''
    const provider = params.get('provider')
    const items = accounts.filter((row) => [row.name, row.email].some(value => value?.toLowerCase().includes(search)) && (!provider || row.provider.split('_')[0] === provider))
    return platformReply(route, { ...numberPage(items, params), configRevision: revision,
      summary: { total: accounts.length, normal: accounts.length, quotaExhausted: 0, rateLimited: 0, disabled: 0, error: 0 },
    })
  })
  await page.route(matchApi(`${platform}/accounts/oauth/start`), route => {
    commands.push({ path: new URL(route.request().url()).pathname, body: route.request().postDataJSON() })
    return platformReply(route, {
      flowId: 'fixture-oauth-flow',
      authorizationUrl: 'https://auth.example.invalid/authorize?state=fixture',
      expiresAt: '2099-01-01T00:00:00Z',
    })
  })
  await page.route(matchApi(`${platform}/accounts/detail`), route => {
    const id = new URL(route.request().url()).searchParams.get('accountId')
    return platformReply(route, { account: accounts.find((entry) => entry.id === id) })
  })
  await page.route(matchApi(`${platform}/accounts/reset-credits`), route => platformReply(route, {
    availableCount: 4,
    credits: [{ id: 'reset-1', status: 'available', title: 'Fixture reset', expiresAt: null, expiresAtDisplay: null, resetType: null }],
  }))
  await page.route(url => /^\/api\/admin\/accounts\/(?:update|delete)$/.test(url.pathname), route => {
    const path = new URL(route.request().url()).pathname
    const body = route.request().postDataJSON()
    commands.push({ path, body })
    if (path.endsWith('/delete')) {
      const index = accounts.findIndex(({ id }) => body.accountIds.includes(id))
      if (index >= 0) accounts.splice(index, 1)
    } else {
      const target = accounts.find(({ id }) => id === body.accountId)
      if (!target) return route.fulfill({ status: 404, json: { code: 404 } })
      Object.assign(target, { name: body.name ?? target.name, enabled: body.enabled,
        status: body.enabled ? 'normal' : 'disabled', concurrencyLimit: body.concurrencyLimit, configRevision: ++revision })
    }
    return platformReply(route, { configRevision: revision })
  })
  await page.route(matchApi(`${platform}/proxies`), route => platformReply(route, numberPage([], new URL(route.request().url()).searchParams)))
  const editableGroups = [...groups]
  await page.route(url => url.pathname === `${platform}/account-groups` || url.pathname === `${platform}/account-groups/options`, route => {
    const params = new URL(route.request().url()).searchParams
    const name = params.get('search')?.toLowerCase() ?? ''
    const enabled = params.get('enabled')
    const platforms = params.get('platform')?.split(',')
    const items = editableGroups.filter((record) => record.name.toLowerCase().includes(name) &&
      (enabled === null || String(record.enabled) === enabled) && (!platforms || platforms.includes(record.platform ?? 'all')))
    if (params.get('sort') === 'name') items.sort((a, b) => a.name.localeCompare(b.name) * (params.get('descending') === 'true' ? -1 : 1))
    return platformReply(route, { ...numberPage(items, params), configRevision: revision })
  })
  await page.route(matchApi(`${platform}/account-groups/create`), route => {
    const path = new URL(route.request().url()).pathname
    const body = route.request().postDataJSON()
    commands.push({ path, body })
    const record = group('group-created', body.name, body)
    editableGroups.unshift(record)
    return platformReply(route, { id: record.id, record, configRevision: ++revision })
  })
  return commands
}
