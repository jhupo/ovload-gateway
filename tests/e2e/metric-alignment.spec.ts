import { expect, test, type Locator } from '../../web/node_modules/@playwright/test'
import type { ListedModelKey } from '../../web/src/api/model-keys'
import type { LedgerRow } from '../../web/src/api/contracts/engagement'
import type { UsageRecord } from '../../web/src/api/observability'
import { newPlan } from '../../web/src/features/subscriptions/data'
import { mockCustomerUsage } from './customer-usage-fixture'
import { matchApi, mockManagementDirectory, platformReply } from './management-directory-fixture'
import { mockTelemetry } from './telemetry-fixture'
import { mockWorkspaceSession } from './workspace-fixture'

async function expectAligned(metrics: Locator) {
  await expect(metrics.first()).toBeVisible()
  for (const metric of await metrics.all()) {
    const rows = await metric.evaluate((element) => {
      const labels = Array.from(element.querySelectorAll('dt'))
      return Array.from(element.querySelectorAll('dd')).map((value, index) => {
        const range = document.createRange()
        range.selectNodeContents(value)
        const amount = range.getBoundingClientRect()
        const label = labels[index].getBoundingClientRect()
        const container = element.getBoundingClientRect()
        return { end: amount.right, start: amount.left, labelEnd: label.right, containerEnd: container.right }
      })
    })
    expect(rows.length).toBeGreaterThan(0)
    for (const row of rows) {
      expect(Math.abs(row.start - rows[0].start)).toBeLessThan(1)
      expect(row.start - row.labelEnd).toBeGreaterThanOrEqual(7)
      expect(row.end).toBeLessThanOrEqual(row.containerEnd + 1)
    }
  }
}

for (const [locale, keyTitle, rpmTitle] of [
  ['en', 'API keys', 'RPM limit'],
  ['zh', 'API 密钥', '每分钟请求上限'],
] as const) {
  for (const width of [1440, 390]) {
    test(`Key records fit ${locale} at ${width}px`, async ({ page }) => {
      await mockWorkspaceSession(page, 'customer', [], locale)
      await page.setViewportSize({ width, height: 900 })
      await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
      const keys: ListedModelKey[] = [60, 1500].map((rpm, index) => ({
        id: `key-${index}`, name: `Fixture key ${index}`, prefix: `fixture-prefix-${index}`,
        tenant_id: 'fixture-tenant', user_id: 'fixture-user', group_id: 'fixture-group',
        billing_source: 'wallet', enabled: index === 0,
        label: null, group_name: 'Fixture group', retail_multiplier_bps: 10_000,
        group_platform: index === 0 ? 'gemini' : null,
        today_usd: '0', lifetime_usd: '12.40',
        limits: { max_concurrency: index + 3, requests_per_minute: rpm },
        expires_at: null, revoked_at: null,
        created_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-01T00:00:00Z', revision: 1,
      }))
      await page.route('**/api/v1/api-key-groups', (route) => route.fulfill({
        json: { items: [{ id: 'fixture-group', name: 'Fixture group' }] },
      }))
      await page.route('**/api/v1/api-keys?*', (route) => route.fulfill({
        json: { items: keys, total: keys.length, page: 1 },
      }))
      await page.goto('/user/api-keys')
      await page.evaluate(() => document.fonts.ready)
      if (width === 390) {
        const card = page.getByText('Fixture key 0', { exact: true }).filter({ visible: true })
        await expect(card).toBeVisible()
        await expect(page.getByText('fixture-prefix-0••••••', { exact: true }).filter({ visible: true })).toBeVisible()
        expect(await card.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true)
        const key = page.getByRole('list', { name: keyTitle }).getByRole('listitem').filter({ has: card })
        await expect(key.getByText(rpmTitle, { exact: true })).toBeVisible()
      } else {
        const table = page.getByRole('table', { name: keyTitle, exact: true })
        await page.getByRole('button', { name: locale === 'en' ? /view/i : /视图/ }).click()
        await page.getByRole('menuitemcheckbox', { name: rpmTitle }).click()
        await expect(table.getByRole('columnheader', { name: rpmTitle })).toBeVisible()
        const limits = table.getByRole('cell', { name: /^(60|1500)$/ })
        await expect(limits).toHaveCount(2)
        const ends = await limits.evaluateAll((cells) => cells.map((cell) => {
          const range = document.createRange()
          range.selectNodeContents(cell)
          return range.getBoundingClientRect().right
        }))
        expect(Math.abs(ends[0] - ends[1])).toBeLessThan(1)
      }
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    })
  }
}

test('group accounting values align across overlapping label lengths', async ({ page }) => {
  await mockManagementDirectory(page)
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
  await page.goto('/groups')
  const metrics = page.locator('tbody [data-slot=metric-list]').filter({ hasText: '$' }).filter({ visible: true })
  await expect(metrics.first()).toContainText('$1.243')
  await page.evaluate(() => document.fonts.ready)
  await expectAligned(metrics)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('usage table opens token and charge breakdowns with aligned values', async ({ page }) => {
  await mockWorkspaceSession(page, 'customer')
  await mockCustomerUsage(page)
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
  await page.goto('/user/usage')
  const table = page.getByRole('table', { name: 'Usage history', exact: true })
  await expect(table.locator('tbody tr')).toHaveCount(12)
  await page.evaluate(() => document.fonts.ready)
  const detailOffsets = () => table.locator('tbody tr').first().getByRole('button', {
    name: /^(Token|Charge|Latency) breakdown$/,
  }).evaluateAll((buttons) => buttons.map((button) => {
    const cell = button.closest('td')
    if (!cell) throw new Error('Missing metric cell')
    return button.getBoundingClientRect().left - cell.getBoundingClientRect().left
  }))
  const offsets = await detailOffsets()
  expect(offsets).toHaveLength(3)
  await page.setViewportSize({ width: 1920, height: 900 })
  expect(await detailOffsets()).toEqual(offsets)
  await page.setViewportSize({ width: 1440, height: 900 })

  const tokenTrigger = table.getByRole('button', { name: 'Token breakdown', exact: true }).first()
  await tokenTrigger.click()
  const tokens = page.getByRole('dialog', { name: 'Token breakdown', exact: true })
  await expect(tokens).toContainText('Cache read')
  await expect(tokens).toContainText('100')
  await page.keyboard.press('Escape')
  await expect(tokens).toBeHidden()
  await expect(tokenTrigger).toBeFocused()

  const chargeTrigger = table.getByRole('button', { name: 'Charge breakdown', exact: true }).first()
  await chargeTrigger.press('Enter')
  const charges = page.getByRole('dialog', { name: 'Charge breakdown', exact: true })
  await expect(charges).toContainText('$0.012')
  const chargeEnds = await charges.locator('dd').evaluateAll((values) =>
    values.map((value) => value.getBoundingClientRect().right)
  )
  expect(chargeEnds).toHaveLength(4)
  expect(Math.max(...chargeEnds) - Math.min(...chargeEnds)).toBeLessThan(1)
  await page.keyboard.press('Escape')
  await expect(charges).toBeHidden()
  await expect(chargeTrigger).toBeFocused()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('administrator usage uses the same detail triggers and aligns them across rows', async ({ page }) => {
  await mockTelemetry(page)
  await page.route((url) => [
    '/api/admin/system/version',
    '/api/admin/usage/insights/overview',
    '/api/admin/usage/insights/diagnostics',
  ].includes(url.pathname), (route) =>
    route.fulfill({ status: 404 })
  )
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  const items = [250, 16010].map((firstTokenLatencyMs, index): UsageRecord => ({
    id: `fixture-usage-${index}`,
    createdAt: '2026-12-10T18:00:00Z',
    createdAtDisplay: '2026-12-10 18:00:00',
    provider: 'gemini',
    model: 'gemini-fixture',
    requestedModel: 'gemini-fixture',
    upstreamModel: null,
    logicalOutcome: 'succeeded',
    route: '/v1/chat/completions',
    clientTransport: 'http_sse',
    upstreamTransport: 'http_sse',
    firstTokenLatencyMs,
    latencyMs: index ? 259290 : 1000,
    latencyDetails: {
      upstreamResponseMs: index ? 259000 : 950,
      upstreamHeadersMs: 120,
      firstEventMs: 230,
      admissionDecisionMs: 12,
      accountSelectionWaitMs: 6,
      transportDecisionWaitMs: 4,
      wsConnectMs: 65,
    },
    tokenDetails: {
      inputTokens: index ? 123_000 : 80, outputTokens: index ? 2_345 : 20,
      cachedInputTokens: 10, cacheWriteInputTokens: 0, reasoningOutputTokens: 5,
      imageInputTokens: null, imageOutputTokens: null,
      totalTokens: index ? 125_345 : 100,
    },
    retailChargeUsd: index ? '123.456' : '0.012',
    retailState: 'settled',
    billing: {
      longContextBillingApplied: false, inputPriceDisplay: '$1.00', outputPriceDisplay: '$2.00',
      cacheReadPriceDisplay: '$0.50', cacheWritePriceDisplay: '$0.00', inputAmountDisplay: '$0.004',
      outputAmountDisplay: '$0.008', cacheReadAmountDisplay: '$0.00', cacheWriteAmountDisplay: '$0.00',
      standardAmountDisplay: '$0.012', totalAmountDisplay: '$0.012',
      serviceTierDisplay: 'Standard', multiplierDisplay: '1.00x',
    },
    errorCode: null, errorMessage: null, clientApiKeyName: null, authenticationKind: null,
    accountId: null, accountEmail: null, accountName: null, accountNotes: null,
    accountPlanType: null, accountPlanTypeDisplay: null, routingGroupRefs: [], routingGroupNamesSnapshot: [],
    reasoningEffort: null, reasoningPreset: null, subagentKind: null, compact: false, serviceTier: null,
    userId: null, userName: null, userEmail: null, pendingChargeUsd: null, fundingSource: null,
    subscriptionId: null, clientIp: null, userAgent: null,
  }))
  let refreshLatency = false
  await page.route(matchApi('/api/admin/usage/records'), (route) => {
    const records = refreshLatency
      ? items.map((item) => ({ ...item, latencyMs: 1050 }))
      : items
    return platformReply(route, { items: records, total: records.length, currentPage: 1, pageSize: 10 })
  })
  await page.goto('/usage')
  const table = page.getByRole('table', { name: 'Requests', exact: true })
  await expect(table.locator('tbody tr')).toHaveCount(2)
  for (const [name, text] of [
    ['Token breakdown', 'Cache read'],
    ['Charge breakdown', '$0.012'],
    ['Latency breakdown', 'Upstream response'],
  ]) {
    const triggers = table.getByRole('button', { name, exact: true })
    await expect.poll(async () => {
      const offsets = await triggers.evaluateAll((buttons) =>
        buttons.map((button) => button.getBoundingClientRect().x)
      )
      return offsets.length === 2 ? Math.abs(offsets[0] - offsets[1]) : Infinity
    }).toBeLessThan(1)
    await triggers.first().click()
    const detail = page.getByRole('dialog', { name, exact: true })
    await expect(detail).toContainText(text)
    if (name === 'Latency breakdown') {
      refreshLatency = true
      await expect(detail).toContainText('1.05s', { timeout: 15000 })
    }
    await page.keyboard.press('Escape')
    await expect(detail).toBeHidden()
    await expect(triggers.first()).toBeFocused()
  }
  const action = table.getByRole('button', { name: 'View request fixture-usage-0', exact: true })
  await expect(action).toHaveAttribute('data-variant', 'ghost')
  expect((await action.boundingBox())?.width).toBe(32)

  await page.setViewportSize({ width: 844, height: 390 })
  for (const name of ['Charge breakdown', 'Latency breakdown']) {
    const trigger = table.getByRole('button', { name, exact: true }).first()
    await trigger.click()
    const detail = page.getByRole('dialog', { name, exact: true })
    await expect(detail).toBeVisible()
    const bounds = await detail.boundingBox()
    expect(bounds?.y).toBeGreaterThanOrEqual(0)
    expect((bounds?.y ?? 0) + (bounds?.height ?? 0)).toBeLessThanOrEqual(391)
    expect(await detail.evaluate((node) => node.scrollHeight > node.clientHeight)).toBe(true)
    await page.keyboard.press('End')
    await expect.poll(() => detail.evaluate((node) => node.scrollTop)).toBeGreaterThan(0)
    await page.keyboard.press('Escape')
    await expect(trigger).toBeFocused()
  }
})


test('managed plan quotas align their three values in the desktop table', async ({ page }) => {
  await mockManagementDirectory(page)
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
  const plan = {
    ...newPlan(), id: 'fixture-plan', name: 'Fixture Studio', published: true,
    dailyCents: 1200, weeklyCents: 4300, monthlyCents: 17500,
  }
  await page.route('**/api/admin/v1/commerce/plans?*', (route) => route.fulfill({
    json: { plans: [plan], records: [], users: [], total: 1 },
  }))
  await page.goto('/orders/plans')
  const quotas = page.locator('tbody td').filter({ hasText: '$175.00' }).locator('p')
  await expect(quotas).toHaveCount(3)
  await page.evaluate(() => document.fonts.ready)
  const starts = await quotas.evaluateAll((rows) => rows.map((row) => {
    const range = document.createRange()
    range.selectNode(row.lastChild!)
    return range.getBoundingClientRect().left
  }))
  expect(Math.max(...starts) - Math.min(...starts)).toBeLessThan(1)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('managed referral records keep credited and paid amounts separately visible', async ({ page }) => {
  await mockManagementDirectory(page)
  await page.setViewportSize({ width: 1440, height: 900 })
  const rebate: LedgerRow = {
    id: 'fixture-rebate', code: 'FIXTURE-REFERRAL',
    user: { id: 'fixture-referrer', name: 'Fixture referrer', email: 'referrer@example.invalid' },
    invitee: { id: 'fixture-invitee', name: 'Fixture invitee', email: 'invitee@example.invalid' },
    at: '2026-12-10T00:00:00Z', amount: 120, credited: 1200, paid: 5800,
    available: 120, frozen: 0, total: 120, balance: 120, rate: '10', status: 'released',
  }
  await page.route('**/api/admin/v1/engagement/referrals', (route) => route.fulfill({
    json: { invitations: [], withdrawals: [], rebates: [rebate] },
  }))
  await page.goto('/referrals/rebates')
  const row = page.getByRole('row').filter({ hasText: rebate.id })
  await expect(row).toBeVisible()
  const payment = row.getByRole('cell').filter({ hasText: '$12.00' })
  await expect(payment).toContainText('¥58.00')
  expect(await payment.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('managed referral date filters and record timestamps use the site time zone', async ({ page }) => {
  await mockManagementDirectory(page)
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.clock.setFixedTime(new Date('2026-12-10T18:00:00Z'))
  await page.route('**/api/v1/site-settings', (route) => route.fulfill({
    json: {
      name: 'Ovload Gateway', subtitle: '', timezone: 'Asia/Shanghai',
      support: '', endpoint: '', revision: 1, logo_url: null,
      logo_width: null, logo_height: null, updated_at: '2026-12-10T08:00:00Z',
    },
  }))
  const base = {
    user: { id: 'fixture-referrer', name: 'Fixture referrer', email: 'referrer@example.invalid' },
    invitee: { id: 'fixture-invitee', name: 'Fixture invitee', email: 'invitee@example.invalid' },
    amount: 120, credited: 1200, paid: 5800, rate: '10', status: 'released',
  }
  await page.route('**/api/admin/v1/engagement/referrals', (route) => route.fulfill({
    json: {
      invitations: [], withdrawals: [], rebates: [
        { ...base, id: 'before-local-midnight', at: '2026-12-10T15:59:59Z' },
        { ...base, id: 'at-local-midnight', at: '2026-12-10T16:00:00Z' },
      ],
    },
  }))
  await page.goto('/referrals/rebates')
  await expect(page.getByRole('columnheader', { name: 'Time', exact: true })).toBeVisible()
  const before = page.getByRole('row', { name: /before-local-midnight/ })
  const after = page.getByRole('row', { name: /at-local-midnight/ })
  await expect(before).toBeVisible()
  await expect(after).toContainText('00:00')
  await page.getByRole('button', { name: 'Start date' }).click()
  await page.getByRole('button', { name: /December 11(?:th)?[,]?/ }).click()
  await expect(after).toBeVisible()
  await expect(before).toHaveCount(0)
})


test('management referrals use one sidebar link and shared overview across all record tabs', async ({ page }) => {
  await mockManagementDirectory(page)
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.route('**/api/admin/v1/engagement/referrals', (route) => route.fulfill({
    json: {
      summary: { available: '12.50', frozen: '2.25', total: '20.75', invited: 9 },
      invitations: [{
        id: 'invited', at: '2026-12-10T00:00:00Z', code: 'INVITE', amount: 150,
        user: { id: 'inviter', name: 'Inviter', email: 'owner@example.invalid' },
        invitee: { id: 'invited', name: 'Invitee', email: 'invited@example.invalid' },
      }],
      rebates: [], withdrawals: [],
    },
  }))
  await page.goto('/referrals/withdrawals')
  const sidebar = page.locator('[data-slot=sidebar-inner]')
  const entry = sidebar.getByRole('link', { name: 'Referral Rewards', exact: true })
  await expect(entry).toHaveAttribute('data-active', 'true')
  await expect(sidebar.locator('a[href^="/referrals/"]')).toHaveCount(1)
  await entry.click()
  await expect(page.getByRole('tab', { name: 'Rebates' })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByTestId('referral-available')).toHaveText('$12.50')
  await expect(page.getByTestId('referral-frozenBalance')).toHaveText('$2.25')
  await expect(page.getByTestId('referral-total')).toHaveText('$20.75')
  await expect(page.getByTestId('referral-invited')).toHaveText('9')
  await page.getByRole('tab', { name: 'Invitations' }).click()
  await expect(page.getByRole('table')).toContainText('$1.50')
  await expect(page.getByTestId('referral-total')).toHaveText('$20.75')
  await page.setViewportSize({ width: 390, height: 844 })
  await expect(page.getByRole('listitem').filter({ hasText: 'INVITE' }).last()).toContainText('$1.50')
  await page.getByRole('tab', { name: 'Transfers' }).click()
  await expect(page).toHaveURL(/\/referrals\/withdrawals$/)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})
