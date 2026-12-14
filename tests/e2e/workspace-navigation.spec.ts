import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import { mockTelemetry } from './telemetry-fixture'

test.use({
  viewport: { width: 1440, height: 800 },
  launchOptions: {
    ignoreDefaultArgs: ['--hide-scrollbars'],
    args: ['--disable-features=OverlayScrollbar'],
  },
})

function workspaceFrame(page: Page) {
  return page.evaluate(() => {
    const root = document.documentElement
    const header = document.querySelector('[data-slot="workspace-route"] header')!
    const { left, right } = header.getBoundingClientRect()
    return { left, right, overflow: root.scrollHeight > root.clientHeight }
  })
}

test('the workspace keeps its horizontal position across the users page and dashboard', async ({ page }) => {
  await mockTelemetry(page)
  await page.goto('/users')
  await expect(page.locator('main[data-layout=fixed]')).toBeVisible()
  const before = await workspaceFrame(page)
  expect(before.overflow).toBe(false)

  await page.getByRole('link', { name: 'Dashboard', exact: true }).click()
  await expect(page.getByTestId('overview-accounts')).toContainText('12')
  const dashboard = await workspaceFrame(page)
  expect(dashboard).toEqual(before)
  await expect.poll(() => page.locator('main').evaluate(
    (element) => element.scrollHeight - element.clientHeight
  )).toBe(0)

  await page.getByRole('combobox', { name: 'Time range' }).click()
  await expect(page.getByRole('option', { name: 'Last 7 days' })).toBeVisible()
  expect(await workspaceFrame(page)).toEqual(dashboard)
  await page.keyboard.press('Escape')

  await page.locator('[data-slot="sidebar"] a[href="/users"]').click()
  await expect(page.locator('main[data-layout=fixed]')).toBeVisible()
  expect(await workspaceFrame(page)).toEqual(before)
})
