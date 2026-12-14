import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockTelemetry } from './telemetry-fixture'

test('management telemetry cards respond to hover and honor reduced motion', async ({ page }) => {
  await mockTelemetry(page)
  await page.emulateMedia({ reducedMotion: 'no-preference' })

  await page.goto('/dashboard')
  const overview = page.getByTestId('overview-accounts')
  await expect(overview).toContainText('12')
  const restingBorder = await overview.evaluate((card) => getComputedStyle(card).borderColor)
  await overview.hover()
  await expect(overview).not.toHaveCSS('border-color', restingBorder)

  for (const [path, selector, count] of [
    ['/monitoring', '[data-testid="request-metric"], [data-testid="system-card"]', 10],
    ['/usage', '[aria-label="Period / provider totals"] > *, [aria-label="Usage insights"] > *', 8],
  ] as const) {
    await page.emulateMedia({ reducedMotion: 'no-preference' })
    await page.goto(path)
    const cards = page.locator(selector)
    await expect(cards).toHaveCount(count)
    for (const card of await cards.all()) {
      await expect(card).toHaveCSS('animation-name', 'card-enter')
    }
    expect(await cards.nth(1).evaluate((card) => parseFloat(getComputedStyle(card).animationDelay))).toBeGreaterThan(0)
    await expect(cards.last()).toHaveCSS('opacity', '1')

    await page.emulateMedia({ reducedMotion: 'reduce' })
    for (const card of await cards.all()) {
      await expect(card).toHaveCSS('animation-name', 'none')
      await expect(card).toHaveCSS('transition-duration', '0s')
    }
  }
})
