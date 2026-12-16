import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockCustomerUsage, usageRecords } from './customer-usage-fixture'
import { mockWorkspaceSession } from './workspace-fixture'

for (const [width, locale, theme] of [
  [1440, 'en', 'light'], [1440, 'en', 'dark'],
  [1440, 'zh', 'light'], [1440, 'zh', 'dark'],
  [390, 'en', 'light'], [390, 'en', 'dark'],
  [390, 'zh', 'light'], [390, 'zh', 'dark'], [320, 'en', 'dark'],
] as const) {
  const mobile = width < 1024
  test.describe(`${width}px ${locale} ${theme}`, () => {
    test.use({ viewport: { width, height: 900 }, isMobile: mobile, hasTouch: mobile })
    test(`customer dashboard at ${width}px in ${locale} and ${theme}`, async ({ page }) => {
      const zh = locale === 'zh'
      await mockWorkspaceSession(page, 'customer', [], locale)
      const usage = await mockCustomerUsage(page)
      await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: theme })
      const errors: string[] = []
      page.on('pageerror', (error) => errors.push(error.message))
      await page.goto('/user/dashboard')
      await expect(page.getByRole('heading', { name: zh ? '仪表盘' : 'Dashboard', exact: true })).toBeVisible()
      await expect(page.locator('html')).toHaveClass(new RegExp(`\\b${theme}\\b`))
      const overview = page.getByTestId('customer-overview')
      await expect(overview).toContainText(zh ? '今日请求' : 'Requests today')
      await expect(overview).toContainText('12')
      await expect(overview).toContainText('$40.00')
      await expect(overview).toContainText('250 ms')
      await expect(page.getByRole('img', { name: zh ? '请求数' : 'Requests', exact: true })).toHaveAttribute('data-ready', 'true')
      expect(usage.trendQueries.at(-1)?.get('bucket')).toBe('hour')
      const recent = page.getByRole('region', { name: zh ? '最近请求' : 'Recent requests', exact: true })
      await expect(recent.getByRole('link', { name: zh ? '查看全部' : 'View all', exact: true })).toHaveCount(0)
      await expect(recent).not.toContainText('Asia/Shanghai')
      const trend = page.getByRole('region', { name: zh ? '用量趋势' : 'Usage trend', exact: true })
      const tabs = trend.getByRole('tablist')
      const panel = await trend.boundingBox()
      const switcher = await tabs.boundingBox()
      expect(panel && switcher && Math.abs(switcher.x + switcher.width / 2 - panel.x - panel.width / 2)).toBeLessThan(1)
      const requestTable = recent.getByRole('table')
      if (mobile) {
        await expect(recent.getByRole('listitem')).toHaveCount(10)
        await recent.getByRole('listitem').first().scrollIntoViewIfNeeded()
        expect(await page.evaluate(() => window.scrollY)).toBeGreaterThan(0)
      } else {
        await expect(requestTable.locator('tbody tr')).toHaveCount(10)
        const headings = await requestTable.locator('th').allTextContents()
        // Sort controls expose the current direction to assistive technology.
        expect(headings.map((name) => name.split(',')[0])).toEqual(
          zh ? ['时间', '模型', '状态', '推理', '类型', 'Token', '费用', '延迟']
            : ['Time', 'Model', 'Status', 'Reasoning', 'Type', 'Token', 'Cost', 'Latency'],
        )
      }
      const detailNames = zh ? ['Token 结构', '费用明细', '延迟明细'] : ['Token breakdown', 'Charge breakdown', 'Latency breakdown']
      for (const [index, name] of detailNames.entries()) {
        const trigger = recent.getByRole('button', { name, exact: true }).first()
        if (mobile) await trigger.tap()
        else {
          await trigger.focus()
          await page.keyboard.press('Enter')
        }
        const details = page.getByRole('dialog', { name, exact: true })
        await expect(details).toBeVisible()
        if (mobile) {
          await expect.poll(() => details.evaluate((element) => {
            const bounds = element.getBoundingClientRect()
            return bounds.left >= 8 && bounds.right <= innerWidth - 8
          })).toBe(true)
        }
        await expect(details).toContainText(['100', '$0.012', '26.7 t/s'][index])
        await page.keyboard.press('Escape')
        await expect(details).toBeHidden()
        await expect(trigger).toBeFocused()
      }
      for (const name of (zh ? ['Token 消耗', '错误率', '延迟'] : ['Token usage', 'Error rate', 'Latency'])) {
        await page.getByRole('tab', { name, exact: true }).click()
        await expect(page.getByRole('img', { name, exact: true })).toBeVisible()
      }
      await expect(trend.getByRole('combobox')).toHaveCount(0)
      await expect(trend.getByRole('heading')).toHaveCount(0)
      await expect(trend.getByRole('button')).toHaveCount(0)
      expect(usage.trendQueries.every((query) => query.get('bucket') === 'hour')).toBe(true)
      await expect(overview).toContainText('$40.00')
      const search = recent.getByRole('textbox', { name: zh ? '搜索模型或请求 ID' : 'Search model or request ID' })
      await search.fill('gemini-fixture')
      await expect(recent.getByText('gpt-fixture', { exact: true })).toHaveCount(0)
      await search.clear()
      const next = recent.getByRole('button', { name: zh ? '下一页' : 'Next page', exact: true })
      const previous = recent.getByRole('button', { name: zh ? '上一页' : 'Previous page', exact: true })
      const records = mobile ? recent.getByRole('listitem') : requestTable.locator('tbody tr')
      await expect(records).toHaveCount(10)
      await next.click()
      await expect(records).toHaveCount(2)
      await previous.click()
      await expect(records).toHaveCount(10)
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
      await records.first().getByRole('link').click()
      await expect(page).toHaveURL(new RegExp(`/user/usage\\?request=${usageRecords[0].request_id}$`))
      await expect(page.getByRole('dialog', { name: zh ? '请求详情' : 'Request', exact: true })).toContainText('Fixture API key')
      expect(errors).toEqual([])
    })
  })
}

test('recent request columns and detail triggers stay aligned as the rows change', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
  await mockWorkspaceSession(page, 'customer')
  await mockCustomerUsage(page)
  const longModel = 'gemini-fixture-with-a-very-long-unbroken-model-identifier'
  await page.route('**/api/v1/usage?*', (route) => {
    const params = new URL(route.request().url()).searchParams
    if (params.get('limit') !== '30') return route.fallback()
    const items = usageRecords.map((record, index) => {
      if (index === 0) return {
          ...record,
          public_model_id: longModel,
          context: { ...record.context, transport: 'http_json' },
          input_tokens: 123_000,
          output_tokens: 65_536,
          total_tokens: 188_536,
          retail_charge_usd: '123.456',
          first_token_ms: 999,
          latency_ms: 1000,
        }
      if (index === 1) return { ...record, first_token_ms: null }
      if (index === 2) return { ...record, output_tokens: 0 }
      if (index === 3) return { ...record, first_token_ms: record.latency_ms }
      if (index === 10) return { ...record, first_token_ms: 899, latency_ms: 9210 }
      return record
    })
    return route.fulfill({ json: { items, next_cursor: null } })
  })
  await page.goto('/user/dashboard')
  const recent = page.getByRole('region', { name: 'Recent requests' })
  const table = recent.getByRole('table')
  const rows = table.locator('tbody tr')
  const measureColumns = () => table.getByRole('columnheader').evaluateAll((headers) =>
    headers.map((header) => header.getBoundingClientRect().width)
  )
  const expectAlignedTriggers = async () => {
    for (const name of ['Token breakdown', 'Charge breakdown', 'Latency breakdown']) {
      const offsets = await table.getByRole('button', { name, exact: true }).evaluateAll((buttons) =>
        buttons.map((button) => button.getBoundingClientRect().x)
      )
      expect(offsets.length).toBeGreaterThan(1)
      expect(Math.max(...offsets) - Math.min(...offsets)).toBeLessThan(1)
    }
  }
  await expect(rows).toHaveCount(10)
  await page.evaluate(() => document.fonts.ready)
  const widths = await measureColumns()
  expect(widths[0]).toBeGreaterThan(widths[1])
  const date = rows.first().locator('time')
  expect(await date.evaluate((element) => {
    const range = document.createRange()
    range.selectNodeContents(element)
    const cell = element.closest('td')
    return range.getClientRects().length === 1 && cell !== null &&
      range.getBoundingClientRect().right < cell.getBoundingClientRect().right
  })).toBe(true)
  expect(await table.getByTitle(longModel).first().evaluate((element) =>
    element.scrollWidth > element.clientWidth
  )).toBe(true)
  await expectAlignedTriggers()

  await recent.getByRole('button', { name: 'Next page', exact: true }).click()
  await expect(rows).toHaveCount(2)
  expect(await measureColumns()).toEqual(widths)
  await expectAlignedTriggers()
  const search = recent.getByRole('textbox', { name: 'Search model or request ID' })
  await search.fill(longModel)
  await expect(rows).toHaveCount(1)
  await expect(rows.first()).toContainText(longModel)
  expect(await measureColumns()).toEqual(widths)
  await search.clear()
  await expect(rows).toHaveCount(10)
  await rows.first().getByRole('link').click()
  await expect(page.getByRole('dialog', { name: 'Request', exact: true })).toBeVisible()
  await page.goBack()
  await expect(rows).toHaveCount(10)
  expect(await measureColumns()).toEqual(widths)

  await page.setViewportSize({ width: 1280, height: 900 })
  await expectAlignedTriggers()
  const longRate = rows.first().getByText('65,536,000 t/s', { exact: true })
  await expect(longRate).toBeVisible()
  for (const index of [1, 2, 3]) {
    await expect(rows.nth(index).getByText('Rate', { exact: true })).toHaveCount(0)
  }
  const requestType = rows.first().getByText('Non-streaming', { exact: true })
  await expect(requestType).toBeVisible()
  expect(await requestType.evaluate((element) =>
    element.scrollWidth <= element.clientWidth
  )).toBe(true)
  await page.setViewportSize({ width: 390, height: 850 })
  const list = recent.getByRole('list')
  const mobileRate = list.getByText('65,536,000 t/s', { exact: true })
  await expect(mobileRate).toBeVisible()
  expect(await mobileRate.evaluate((element) =>
    element.scrollWidth <= element.clientWidth + 1
  )).toBe(true)
  await list.getByRole('button', { name: 'Latency breakdown', exact: true }).first().click()
  await expect(page.getByRole('dialog', { name: 'Latency breakdown' })).toContainText('65,536,000 t/s')
})

test('an empty usage trend shows a zero baseline on every tab', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 650 })
  await mockWorkspaceSession(page, 'customer')
  await mockCustomerUsage(page)
  await page.clock.setFixedTime(new Date('2026-12-10T15:59:00Z'))
  await page.route('**/api/v1/usage/trend?*', (route) => route.fulfill({ json: { items: [] } }))
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.goto('/user/dashboard')

  const trend = page.getByRole('region', { name: 'Usage trend' })
  for (const name of ['Requests', 'Token usage', 'Error rate', 'Latency']) {
    await trend.getByRole('tab', { name, exact: true }).click()
    const chart = trend.getByRole('img', { name, exact: true })
    await expect(chart).toHaveAttribute('data-ready', 'true')
    const line = chart.locator('svg path[stroke-width="2"][stroke-dasharray]')
    await expect(line).toHaveCount(1)
    const { width, height } = await line.evaluate((element) => {
      if (!(element instanceof SVGPathElement)) throw new Error('Expected an SVG path')
      const bounds = element.getBBox()
      return { width: bounds.width, height: bounds.height }
    })
    expect(width).toBeGreaterThan(100)
    expect(height).toBeLessThan(1)
    await expect.poll(() => page.locator('main').evaluate((element) =>
      element.scrollHeight - element.clientHeight
    )).toBe(0)
  }
})

test('disabled customer features redirect within the workspace', async ({ page }) => {
  await mockWorkspaceSession(page, 'customer')
  await mockCustomerUsage(page)
  await page.route('**/api/v1/workspace/visibility', (route) => route.fulfill({
    json: { channelStatus: false, lottery: false, referral: false, recharge: true, securityAudit: true },
  }))
  for (const path of ['/user/channel-status', '/user/lottery']) {
    await page.goto(path)
    await expect(page).toHaveURL(/\/user\/dashboard$/)
  }
  const sidebar = page.locator('[data-slot=sidebar-inner]')
  await expect(sidebar.getByRole('link', { name: 'Channel status', exact: true })).toHaveCount(0)
  await expect(sidebar.getByText('User management', { exact: true })).toHaveCount(0)
})

for (const viewport of [
  { width: 1440, height: 900 },
  { width: 1280, height: 650 },
  { width: 1024, height: 768 },
]) {
  test(`only request rows scroll at ${viewport.width}×${viewport.height}`, async ({ page }) => {
    await page.setViewportSize(viewport)
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await mockWorkspaceSession(page, 'customer')
    await mockCustomerUsage(page)
    await page.goto('/user/dashboard')

    const recent = page.getByRole('region', { name: 'Recent requests' })
    const table = recent.getByRole('table')
    const rows = table.locator('tbody tr')
    const scroller = recent.locator('[aria-busy]').filter({ has: page.getByRole('table') })
    const next = recent.getByRole('button', { name: 'Next page' })
    const fixed = [
      page.getByRole('heading', { name: 'Dashboard', exact: true }),
      page.getByTestId('customer-overview'),
      page.getByRole('img', { name: 'Requests', exact: true }),
      recent.getByRole('textbox', { name: 'Search model or request ID' }),
      next,
    ]

    await expect(rows).toHaveCount(10)
    await expect(fixed[2]).toHaveAttribute('data-ready', 'true')
    await page.evaluate(() => document.fonts.ready)
    for (const item of fixed) await expect(item).toBeInViewport({ ratio: 1 })
    await expect.poll(() => scroller.evaluate((element) => {
      const viewport = element.getBoundingClientRect()
      return [...element.querySelectorAll('thead, tbody > tr:first-child')].every((row) => {
        const bounds = row.getBoundingClientRect()
        return bounds.top >= viewport.top && bounds.bottom <= viewport.bottom
      })
    })).toBe(true)
    const positions = () => Promise.all(
      [...fixed, table.locator('thead')].map((item) => item.boundingBox())
    )
    const scrollTop = () => scroller.evaluate((element) => element.scrollTop)
    const before = await positions()
    await scroller.hover()
    await page.mouse.wheel(0, 600)
    await expect.poll(scrollTop).toBeGreaterThan(0)
    expect(await positions()).toEqual(before)
    expect(await page.evaluate(() => document.documentElement.scrollHeight)).toBe(viewport.height)
    expect(await page.locator('main').evaluate((element) => element.scrollHeight - element.clientHeight)).toBe(0)

    await next.click()
    await expect(rows).toHaveCount(2)
    await expect.poll(scrollTop).toBe(0)
  })
}

test('customer routes require an authenticated session', async ({ page }) => {
  await page.route('**/api/**/session', (route) => route.fulfill({
    status: 401, json: { error: { code: 'identity.unauthorized', message: 'Unauthorized' } },
  }))
  await page.goto('/user/dashboard')
  await expect(page).toHaveURL(/\/sign-in(?:\?|$)/)
})

test('customer inbox shows ten newest notices and returns to the list from details', async ({ page }) => {
  await mockWorkspaceSession(page, 'customer')
  await mockCustomerUsage(page)
  const notices = Array.from({ length: 12 }, (_, index) => ({
    id: String(index), title: `Notice ${index}`, content: `Content ${index}`,
    revision: 1, delivery: 'silent', read: false,
    createdAt: new Date(Date.UTC(2026, 0, index + 1)).toISOString(),
  }))
  await page.route('**/api/v1/engagement/announcements', (route) => route.fulfill({ json: notices }))
  await page.goto('/user/dashboard')
  await page.getByRole('button', { name: 'Announcements', exact: true }).click()
  const inbox = page.getByRole('dialog', { name: 'Announcements', exact: true })
  await expect(inbox.locator('tbody tr')).toHaveCount(10)
  await expect(inbox.locator('tbody tr').first()).toContainText('Notice 11')
  await inbox.getByRole('button', { name: 'Notice 11' }).click()
  await expect(page.getByRole('dialog', { name: 'Notice 11' })).toContainText('Content 11')
  await page.keyboard.press('Escape')
  await expect(inbox).toBeVisible()
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Contact support' }).click()
  await expect(page.getByRole('link', { name: 'Help center' }).last()).toBeVisible()
})
