import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockTelemetry } from './telemetry-fixture'

for (const mobile of [false, true]) {
  test(`operations monitoring ${mobile ? 'mobile' : 'desktop'}`, async ({ page }, testInfo) => {
    await page.setViewportSize(mobile ? { width: 390, height: 844 } : { width: 1440, height: 900 })
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: mobile ? 'dark' : 'light' })
    const { snapshots } = await mockTelemetry(page)
    const errors: string[] = []
    page.on('pageerror', error => errors.push(error.message))

    await page.goto('/monitoring')
    await expect(page.getByRole('heading', { name: 'Operations monitoring', exact: true })).toBeVisible()
    const active = page.getByTestId('active-requests')
    const overview = page.getByTestId('request-overview')
    const throughput = page.getByTestId('provider-throughput')
    const systems = page.getByTestId('system-status')
    await expect(overview.getByTestId('request-metric')).toHaveCount(4)
    await expect(systems.getByTestId('system-card')).toHaveCount(6)
    await expect(systems).toContainText('Queue: 0')
    await expect(systems).toContainText('Written: 42')
    await expect(active.getByTestId('active-request-row')).toHaveCount(6)
    await expect(active.getByTestId('active-request-summary')).toHaveText('6 users · 21 requests')
    await expect(throughput.getByRole('img').locator('svg')).toBeVisible()
    const activeBox = (await active.boundingBox())!
    const throughputBox = (await throughput.boundingBox())!
    if (mobile) {
      await page.setViewportSize({ width: 320, height: 700 })
      const viewport = active.locator('[data-slot=table-container]')
      expect(await viewport.evaluate(element => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(1)
      const concurrent = active.getByRole('columnheader', { name: 'Concurrent' })
      expect(await concurrent.evaluate(element => {
        const text = document.createRange()
        text.selectNodeContents(element)
        return text.getClientRects().length
      })).toBe(1)
      await page.setViewportSize({ width: 390, height: 844 })
      expect(activeBox.height).toBeLessThanOrEqual(256)
      expect(throughputBox.y).toBeGreaterThan(activeBox.y + activeBox.height)
      const upstream = overview.getByText('Upstream', { exact: true })
      expect(await upstream.evaluate(element =>
        element.getBoundingClientRect().height <= Number.parseFloat(getComputedStyle(element).lineHeight) + 1
      )).toBe(true)
    } else {
      expect(throughputBox.y).toBeCloseTo(activeBox.y, 0)
      expect(throughputBox.x).toBeGreaterThan(activeBox.x + activeBox.width)
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    await expect.poll(() => snapshots.length).toBeGreaterThan(1)
    await page.screenshot({ path: testInfo.outputPath('monitoring.png'), animations: 'disabled', fullPage: true })

    const detail = overview.getByRole('button', { name: /^Details:/ }).first()
    await detail.click()
    await expect(page.getByRole('dialog')).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(detail).toBeFocused()

    const filters = page.getByTestId('monitoring-filters')
    await filters.getByRole('combobox', { name: 'Provider', exact: true }).click()
    await page.getByRole('option', { name: 'Grok', exact: true }).click()
    await filters.getByRole('combobox', { name: 'Group', exact: true }).click()
    await page.getByRole('option', { name: 'Staging', exact: true }).click()
    await expect(active.getByTestId('active-request-row')).toHaveCount(1)
    await expect(active).toContainText('ava.sun')

    await filters.getByRole('combobox', { name: 'Time range', exact: true }).click()
    await page.getByRole('option', { name: '7 days', exact: true }).click()
    await expect.poll(() => snapshots.some(params => params.get('provider') === 'xai' &&
      params.get('group_id') === 'group-5' &&
      Date.parse(params.get('to')!) - Date.parse(params.get('from')!) === 604800000)).toBe(true)

    const logs = page.getByTestId('system-logs')
    await expect(logs.getByText('Request ended', { exact: true }).filter({ visible: true })).toBeVisible()
    await logs.getByRole('combobox', { name: 'Log level', exact: true }).click()
    await page.getByRole('option', { name: 'WARN', exact: true }).click()
    await expect(logs.getByText('Upstream retry scheduled', { exact: true }).filter({ visible: true })).toBeVisible()
    await expect(logs.getByText('Request ended', { exact: true })).toHaveCount(0)
    expect(errors).toEqual([])
  })
}
