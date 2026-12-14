import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockTelemetry } from './telemetry-fixture'

for (const mobile of [false, true]) {
  test(`management dashboard ${mobile ? 'mobile' : 'desktop'}`, async ({ page }, testInfo) => {
    await page.setViewportSize(mobile ? { width: 390, height: 844 } : { width: 1440, height: 900 })
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: mobile ? 'dark' : 'light' })
    await mockTelemetry(page)
    const errors: string[] = []
    page.on('pageerror', error => errors.push(error.message))
    await page.goto('/dashboard')
    await expect(page.getByRole('heading', { name: 'Dashboard', exact: true })).toBeVisible()
    const overview = page.getByTestId('overview-metrics')
    await expect(overview).toHaveAttribute('aria-busy', 'false')
    await expect(page.getByTestId('overview-accounts')).toContainText('12')
    await expect(page.getByTestId('overview-requests')).toContainText('1,205')
    await expect(page.getByTestId('overview-tokens')).toContainText('1.2M')
    await expect(page.getByTestId('overview-users')).toContainText('42')
    await expect(page.getByTestId('overview-users').locator('[data-slot=overview-footer]')).toContainText('654')
    const cards = await overview.locator('[data-testid^=overview-]').evaluateAll(nodes => nodes.map(node => {
      const { x, y } = node.getBoundingClientRect()
      return { x, y, fits: node.scrollWidth <= node.clientWidth }
    }))
    expect(new Set(cards.map(({ x }) => x)).size).toBe(mobile ? 2 : 4)
    expect(new Set(cards.map(({ y }) => y)).size).toBe(mobile ? 2 : 1)
    expect(cards.every(({ fits }) => fits)).toBe(true)
    await expect(page.locator('[data-slot=sparkline]:visible')).toHaveCount(4)
    await expect(page.getByRole('button', { name: 'More metrics' })).toHaveCount(0)
    await expect(page.getByTestId('metric-avgResponse')).toContainText('240 ms')
    const chart = page.getByTestId('analytics-card').getByRole('img', { name: 'Token usage', exact: true })
    await expect(chart.locator('svg')).toBeVisible()
    if (mobile) {
      await chart.scrollIntoViewIfNeeded()
      await expect(chart).toBeInViewport({ ratio: 1 })
      expect(await page.evaluate(() => window.scrollY)).toBeGreaterThan(0)
    }
    const legend = page.getByTestId('trend-legend').getByRole('button')
    await expect(legend).toHaveCount(5)
    await legend.first().click()
    await expect(legend.first()).toHaveAttribute('aria-pressed', 'false')
    await legend.first().click()
    await expect(legend.first()).toHaveAttribute('aria-pressed', 'true')
    await page.screenshot({ path: testInfo.outputPath('dashboard.png'), animations: 'disabled' })
    await page.getByRole('combobox', { name: 'Time range' }).click()
    await page.getByRole('option', { name: 'Last 7 days', exact: true }).click()
    await expect(page.getByTestId('overview-requests')).toContainText('8,405')
    await expect(page.getByTestId('overview-users')).toContainText('84')
    await expect(page.getByTestId('overview-users').locator('[data-slot=overview-footer]')).toContainText('654')
    const hourly = page.waitForRequest(request => {
      const url = new URL(request.url())
      return url.pathname === '/api/admin/dashboard/trend' && url.searchParams.get('granularity') === 'hour'
    })
    await page.getByRole('combobox', { name: 'Granularity' }).click()
    await page.getByRole('option', { name: 'Hourly', exact: true }).click()
    await hourly
    await expect(page.getByTestId('overview-requests')).toContainText('8,405')
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    expect(errors).toEqual([])
  })
}

test('renders dashboard data before the deferred chart runtime finishes loading', async ({ page }) => {
  await mockTelemetry(page)
  let releaseRuntime!: () => void
  const runtimeGate = new Promise<void>(resolve => { releaseRuntime = resolve })
  let runtimeRequested = false
  await page.route(/\/(?:src\/components\/telemetry-chart-runtime\.ts|assets\/telemetry-chart-runtime-[^/]+\.js)(?:\?|$)/, async route => {
    runtimeRequested = true
    await runtimeGate
    await route.continue()
  })
  const chart = page.getByTestId('analytics-card').getByRole('img', { name: 'Token usage', exact: true })
  try {
    await page.goto('/dashboard')
    await expect(page.getByTestId('overview-requests')).toContainText('1,205')
    await expect.poll(() => runtimeRequested).toBe(true)
    await expect(chart).toHaveAttribute('data-ready', 'false')
  } finally {
    releaseRuntime()
  }
  await expect(chart.locator('svg')).toBeVisible()
  await expect(chart).toHaveAttribute('data-ready', 'true')
})
