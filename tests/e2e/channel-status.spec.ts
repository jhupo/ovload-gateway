import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import type { ChannelStatusGroupDto, ChannelStatusSnapshot, ChannelStatusWindow } from '../../web/src/api/workspace-settings'
import { mockWorkspaceSession } from './workspace-fixture'

async function mockStatus(page: Page, empty = false) {
  const windows: ChannelStatusWindow[] = []
  await page.route('**/api/v1/channel-status?*', (route) => {
    const window = new URL(route.request().url()).searchParams.get('window') as ChannelStatusWindow
    windows.push(window)
    const history = Array.from({ length: window === '90m' ? 18 : 24 }, (_, index) => ({
      bucket: new Date(Date.UTC(2026, 11, 10, 0, index * 5)).toISOString(),
      status: 'healthy' as const,
      availability: 99,
      cacheRate: 50,
      firstTokenMs: 250,
      requests: 20,
    }))
    const sources: Pick<ChannelStatusGroupDto, 'id' | 'name' | 'providerCounts'>[] = [
      { id: 'group-openai', name: 'Codex', providerCounts: { openai: 1, openai_api: 1 } },
      { id: 'group-gemini', name: 'Gemini Studio', providerCounts: { gemini: 1 } },
    ]
    const snapshot: ChannelStatusSnapshot = {
      window,
      fetchedAt: '2026-12-10T00:00:00Z',
      summary: { availability: 99, cacheRate: 50 },
      thresholds: {
        samples: 5, errorWarning: 1, errorCritical: 10, ttftTarget: 250,
        ttftWarning: 500, ttftCritical: 1000, cacheWarning: 30, cacheCritical: 10,
      },
      groups: (empty ? [] : sources).map<ChannelStatusGroupDto>((group) => ({
        ...group, enabled: true, health: 'healthy', availability: 99, cacheRate: 50,
        firstTokenMs: 250, totalRequests: 20, history,
      })),
    }
    return route.fulfill({ json: snapshot })
  })
  return windows
}

test.beforeEach(async ({ page }) => {
  await mockWorkspaceSession(page, 'customer')
  await page.emulateMedia({ reducedMotion: 'reduce' })
})

test('groups live status by platform and requests the observation window selected by keyboard', async ({ page }) => {
  const windows = await mockStatus(page)
  await page.goto('/user/channel-status')
  await expect(page.getByRole('heading', { name: 'Channel status', exact: true })).toBeVisible()
  const openai = page.getByRole('region', { name: 'OpenAI', exact: true })
  await expect(openai.getByRole('heading', { name: 'Codex' })).toBeVisible()
  await expect(page.getByRole('region', { name: 'Gemini', exact: true })).toContainText('Gemini Studio')
  const initial = page.getByRole('radio', { name: '24h', exact: true })
  await expect(initial).toBeChecked()
  await initial.focus()
  await page.keyboard.press('Home')
  const short = page.getByRole('radio', { name: '90m', exact: true })
  await expect(short).toBeFocused()
  await expect(short).toBeChecked()
  const history = openai.getByRole('list', { name: '18 recent intervals' })
  await expect(history.getByRole('listitem')).toHaveCount(18)
  await history.getByRole('listitem').first().focus()
  await expect(page.getByRole('tooltip')).toContainText('Availability')
  await expect(page.getByRole('tooltip')).toContainText('First token')
  expect(windows[0]).toBe('24h')
  expect(windows.at(-1)).toBe('90m')
})

test('mobile status displays each groups metrics without expansion', async ({ page }) => {
  await mockStatus(page)
  await page.setViewportSize({ width: 390, height: 900 })
  await page.goto('/user/channel-status')
  await expect(page.getByRole('heading', { name: 'Gemini Studio' })).toBeVisible()
  const histories = page.getByRole('list', { name: '24 recent intervals' })
  await expect(histories).toHaveCount(2)
  await expect(histories.last()).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
})

test('shows empty and request failure states and can retry', async ({ page }) => {
  await mockStatus(page, true)
  let failing = true
  await page.route('**/api/v1/channel-status?*', (route) => {
    if (!failing) return route.fallback()
    return route.fulfill({ status: 503, json: { error: { code: 'identity.fixture_unavailable', message: 'Status temporarily unavailable' } } })
  })
  await page.goto('/user/channel-status')
  await expect(page.getByText('Status temporarily unavailable', { exact: true })).toBeVisible()
  failing = false
  await page.getByRole('button', { name: 'Retry', exact: true }).press('Enter')
  await expect(page.getByText('No monitoring groups configured', { exact: true })).toBeVisible()
})
