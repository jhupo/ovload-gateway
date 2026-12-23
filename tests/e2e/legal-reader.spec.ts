import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockWorkspaceSession } from './workspace-fixture'

const terms = '95b7c516-c8de-48f2-9f5e-75f04fe4bb78'
const previousTerms = '42be06ef-c47c-4d3b-b994-b49ddae4473d'
const usage = '3dc48c04-ce76-4523-84c8-01b4d1f206fa'
const published = '2026-12-10T08:00:00Z'
const summaries = {
  terms: { slug: 'terms', category: 'terms', release_id: terms, version: 'v2.0', published_at: published, effective_at: published },
  usage: { slug: 'usage', category: 'usage-policy', release_id: usage, version: 'v1.0', published_at: published, effective_at: published },
}
const history = { ...summaries.terms, release_id: previousTerms, version: 'v1.0' }

test('the settings save button publishes a single-language draft and reloads both locales', async ({ page }) => {
  await mockWorkspaceSession(page, 'management', ['security.settings.manage'])
  const job = 'fc2dc70e-5423-4fd5-9730-5727eadd9a46'
  const draft = {
    revision: 4, category: 'terms', position: 0, version: 'v2.0',
    titles: { en: 'Terms', zh: '' },
    sections: [{ id: 'scope', level: 2, titles: { en: 'Scope', zh: '' },
      markdown: { en: 'Terms apply.', zh: '' } }],
  }
  let published = false
  await page.route('**/api/admin/v1/legal/documents', (route) => route.fulfill({ json: {
    revision: published ? 2 : 1, required_slugs: ['terms'], items: [{
      slug: 'terms', category: 'terms', position: 0,
      current_release_id: published ? terms : previousTerms,
      current_version: published ? 'v2.0' : 'v1.0', draft: published ? null : draft,
    }],
  } }))
  await page.route('**/api/admin/v1/legal/documents/terms/draft', async (route) => {
    expect(route.request().method()).toBe('PUT')
    const input = route.request().postDataJSON()
    expect(input).toEqual({
      version: expect.stringMatching(/^v[0-9a-f-]{36}$/),
      category: 'terms', position: 0, titles: { en: 'Terms', zh: 'Terms' },
      sections: [{ id: 'section-1', level: 2, titles: { en: 'Scope', zh: 'Scope' },
        markdown: { en: 'Terms apply.', zh: 'Terms apply.' } }],
    })
    await route.fulfill({ json: { ...input, revision: 5 } })
  })
  await page.route('**/api/admin/v1/legal/publications', async (route) => {
    expect(route.request().postDataJSON()).toEqual({
      drafts: [{ slug: 'terms', revision: 5 }], required_slugs: ['terms'],
    })
    await route.fulfill({ status: 202, json: { id: job, status: 'pending', error: null } })
  })
  await page.route(`**/api/admin/v1/legal/publications/${job}`, (route) => {
    published = true
    return route.fulfill({ json: { id: job, status: 'published', error: null } })
  })

  await page.goto('/legal-settings')
  await expect(page).toHaveURL(/\/general-settings\?tab=legal$/)
  const title = page.getByRole('textbox', { name: 'Document name' })
  await expect(title).toHaveValue('Terms')
  const save = page.getByRole('button', { name: 'Save', exact: true })
  await save.click()
  await expect(title).toHaveValue('Terms of service')
  await expect(page.getByRole('textbox', { name: 'Markdown content' })).toHaveValue(/## 1\. Overview/)
  await page.getByRole('button', { name: '中文', exact: true }).click()
  await expect(title).toHaveValue('服务条款')
  await expect(save).toBeDisabled()
})

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('i18nextLng', 'en'))
  await page.route(url => url.pathname.startsWith('/api/v1/legal/'), async route => {
    const url = new URL(route.request().url())
    const locale = url.searchParams.get('lang') === 'zh' ? 'zh' : 'en'
    const zh = locale === 'zh'
    const termsTitle = zh ? '服务条款' : 'Terms of service'
    const usageTitle = zh ? '使用政策' : 'Usage policy'
    const docs = [{ ...summaries.terms, title: termsTitle }, { ...summaries.usage, title: usageTitle }]
    const termsSections = [
      { id: 'terms-intro', level: 2, title: zh ? '1. 概述' : '1. Overview', markdown: zh ? '欢迎阅读。' : 'Read these legal terms.' },
      { id: 'account', level: 2, title: zh ? '2. 账号义务' : '2. Account obligations', markdown: ('Keep access credentials private.\n\n').repeat(30) },
    ]
    const usageSections = [
      { id: 'use', level: 2, title: 'Responsible use', markdown: 'The unique search phrase appears in this paragraph.\n\n| Result | Status |\n| --- | --- |\n| Use | Accepted |' },
    ]
    if (url.pathname.endsWith('/search-index')) {
      return route.fulfill({ json: { revision: 1, items: [
        { slug: 'usage', release_id: usage, title: usageTitle, section_id: 'use', section_title: 'Responsible use', text: 'The unique search phrase appears in this paragraph.' },
      ] } })
    }
    if (url.pathname.endsWith('/documents')) return route.fulfill({ json: { revision: 1, items: docs } })
    if (url.pathname.endsWith('/terms/versions')) {
      return route.fulfill({ json: { items: [docs[0], { ...history, title: termsTitle }], next_cursor: null } })
    }
    if (url.pathname.endsWith(`/${previousTerms}`)) {
      return route.fulfill({ json: { ...history, title: termsTitle, locale, sections: termsSections } })
    }
    if (url.pathname.endsWith(`/${terms}`)) return route.fulfill({ json: { ...docs[0], locale, sections: termsSections } })
    if (url.pathname.endsWith(`/${usage}`)) return route.fulfill({ json: { ...docs[1], locale, sections: usageSections } })
    return route.fulfill({ status: 404, json: { error: { code: 'identity.not_found' } } })
  })
})

test('legal reader preserves language, history, and a shareable chapter anchor', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/legal?lang=en')
  await expect(page.getByRole('heading', { name: 'Terms of service', level: 1 })).toBeVisible()
  await page.getByRole('navigation', { name: 'Contents' }).getByRole('link', { name: '2. Account obligations', exact: true }).click()
  await expect(page).toHaveURL(/#account$/)
  const chapter = page.getByRole('heading', { name: 'Account obligations' })
  await expect(chapter).toBeFocused()
  await expect(chapter).toBeInViewport()
  const header = await page.locator('.legal-topbar').boundingBox()
  const section = await chapter.boundingBox()
  expect(section?.y).toBeGreaterThan(header?.height ?? 0)
  const rails = await page.locator('.legal-desktop-contents, .legal-details').evaluateAll((elements) =>
    elements.map((element) => ({ top: element.getBoundingClientRect().top, position: getComputedStyle(element).position })))
  expect(rails.map(({ position }) => position)).toEqual(['sticky', 'sticky'])
  expect(rails[0].top).toBeCloseTo(rails[1].top, 0)
  await page.getByRole('button', { name: 'Reading language' }).click()
  await page.getByRole('menuitemradio', { name: '简体中文', exact: true }).click()
  await expect(page).toHaveURL(/lang=zh#account$/)
  await expect(page.getByRole('heading', { name: '账号义务' })).toBeFocused()
  await page.getByText('版本记录', { exact: true }).click()
  await page.getByRole('link', { name: /v1\.0/ }).click()
  await expect(page).toHaveURL(new RegExp(`/versions/${previousTerms}\\?lang=zh`))
  await expect(page.getByRole('link', { name: '查看当前版本' })).toBeVisible()
  await expect(page.getByRole('button', { name: '下载 PDF', exact: true })).toHaveCount(0)
  await expect(page.getByRole('button', { name: '打印', exact: true })).toHaveCount(0)
})

test('chapter scroll and document switches keep the desktop rails and tab underline in place', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 720 })
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await page.goto('/legal/terms?lang=en')
  const tabs = page.getByRole('navigation', { name: 'Legal documents' })
  const chapter = page.getByRole('navigation', { name: 'Contents' }).getByRole('link', { name: /Account obligations/ })
  await expect(chapter).toBeVisible()
  await page.evaluate(() => document.fonts.ready)

  const record = () => page.evaluate(() => new Promise<{
    y: number
    underlineY?: number
    underlineX?: number
    rails: number[]
    title?: string
  }[]>((resolve) => {
    document.addEventListener('click', () => {
      const start = performance.now()
      const frames: { y: number; underlineY?: number; underlineX?: number; rails: number[]; title?: string }[] = []
      function sample(time: number) {
        const bar = document.querySelector('.legal-topbar')?.getBoundingClientRect()
        const underline = document.querySelector('[data-slot="tabs-05-indicator"]')?.getBoundingClientRect()
        frames.push({
          y: scrollY,
          underlineY: underline && bar ? underline.top - bar.top : undefined,
          underlineX: underline?.left,
          rails: Array.from(document.querySelectorAll('.legal-desktop-contents, .legal-details'), element => element.getBoundingClientRect().top),
          title: document.querySelector('.legal-heading h1')?.textContent ?? undefined,
        })
        if (time - start < 900) requestAnimationFrame(sample)
        else resolve(frames)
      }
      sample(start)
    }, { capture: true, once: true })
  }))

  const chapterFlight = record()
  await chapter.click()
  const chapterFrames = await chapterFlight
  expect(new Set(chapterFrames.map(frame => frame.y)).size).toBeGreaterThan(4)
  expect(chapterFrames.every(frame => frame.rails.length === 2 && frame.rails.every((rail, index) =>
    Math.abs(rail - chapterFrames[0].rails[index]) < 1))).toBe(true)
  await expect(page.getByRole('heading', { name: /Account obligations/ })).toBeFocused()

  const tabFlight = record()
  await tabs.getByRole('link', { name: 'Usage policy', exact: true }).click()
  const tabFrames = await tabFlight
  expect(new Set(tabFrames.map(frame => frame.underlineX)).size).toBeGreaterThan(4)
  for (const frames of [chapterFrames, tabFrames]) {
    const initialY = frames[0].underlineY
    expect(initialY).toBeDefined()
    expect(frames.every(frame => frame.underlineY !== undefined && Math.abs(frame.underlineY - initialY!) < 1)).toBe(true)
  }
  expect(tabFrames.every(frame => frame.title === 'Usage policy' ? frame.y === 0 : frame.title === 'Terms of service' && frame.y > 0)).toBe(true)
  await expect(page.getByRole('heading', { name: 'Usage policy', level: 1 })).toBeVisible()
})

test('320px dark reader can navigate from the contents and search', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 760 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
  let indexRequests = 0
  page.on('request', request => {
    if (request.url().includes('/legal/search-index?')) indexRequests++
  })
  await page.goto('/legal/terms?lang=en&from=sign-in')
  await expect(page.getByRole('heading', { name: 'Terms of service', level: 1 })).toBeVisible()
  await expect(page.locator('html')).toHaveClass(/dark/)
  await expect(page.getByRole('link', { name: 'Back to sign in' })).toHaveCount(0)
  await expect(page.locator('.legal-brand')).toHaveAttribute('href', '/sign-in')
  expect(indexRequests).toBe(0)
  const contentsButton = page.getByRole('button', { name: /Contents ·/ })
  await expect(contentsButton).toBeInViewport({ ratio: 1 })
  await contentsButton.click()
  const contents = page.getByRole('dialog', { name: 'Contents' })
  await expect(contents.getByRole('link', { name: /Overview/ })).toBeFocused()
  await contents.getByRole('link', { name: /Account obligations/ }).click()
  await expect(page.getByRole('heading', { name: 'Account obligations' })).toBeFocused()
  await expect(contentsButton).toHaveText('Contents · 2/2')
  await page.getByRole('button', { name: 'Back to top' }).click()
  await expect(page).not.toHaveURL(/#account$/)
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(0)
  await expect(page.getByRole('heading', { name: 'Terms of service', level: 1 })).toBeFocused()
  await page.getByRole('button', { name: 'Search legal documents' }).click()
  await page.getByRole('searchbox', { name: 'Search titles, sections, and content' }).fill('ＵＮＩＱＵＥ search phrase')
  await page.getByRole('link', { name: /Responsible use/ }).click()
  await expect(page).toHaveURL(new RegExp(`/legal/usage/versions/${usage}.*#use$`))
  await expect(page.getByRole('heading', { name: 'Responsible use' })).toBeFocused()
  await expect(page.getByRole('table')).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320)
})

test('the site name goes back to the originating form after switching documents', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/legal/terms?lang=en&from=sign-up')
  const tabs = page.getByRole('navigation', { name: 'Legal documents' })
  for (const title of ['Usage policy', 'Terms of service', 'Usage policy']) {
    await tabs.getByRole('link', { name: title, exact: true }).click()
    await expect(page.getByRole('heading', { name: title, level: 1 })).toBeVisible()
    await expect(tabs.getByRole('link', { name: title, exact: true })).toHaveAttribute('aria-current', 'page')
  }
  await page.locator('.legal-brand').click()
  await expect(page).toHaveURL(/\/sign-up$/)
})

test('320px reader keeps the chapter and contents without a document details control', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 320, height: 568 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
  await page.goto('/legal/terms?lang=en#account')
  const contents = page.getByRole('button', { name: /Contents ·/ })
  const dialog = page.getByRole('dialog', { name: 'Contents' })
  const details = page.getByRole('complementary', { name: 'Document details' })
  await expect(page.getByRole('button', { name: 'Document details', includeHidden: true })).toHaveCount(0)
  await expect(details).toHaveCount(0)
  const chapter = page.getByRole('heading', { name: 'Account obligations' })
  await expect(chapter).toBeFocused()
  await expect(contents).toBeInViewport({ ratio: 1 })
  await page.screenshot({ path: testInfo.outputPath('mobile-reader.png') })
  const initialY = await page.evaluate(() => scrollY)
  expect(initialY).toBeGreaterThan(0)

  await contents.click()
  await expect(dialog).toBeVisible()
  expect(await page.evaluate(() => scrollY)).toBe(initialY)
  await expect(dialog.getByRole('link', { name: /Account obligations/ })).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await expect(contents).toBeFocused()
  await expect(page).toHaveURL(/#account$/)
  expect(await page.evaluate(() => scrollY)).toBe(initialY)

  await page.getByRole('button', { name: 'Back to top' }).click()
  await expect.poll(() => page.evaluate(() => scrollY)).toBe(0)
  await page.screenshot({ path: testInfo.outputPath('mobile-reader-top.png') })

  await contents.click()
  await expect(dialog).toBeVisible()
  await page.setViewportSize({ width: 1440, height: 900 })
  await expect(dialog).toBeHidden()
  await expect(page.getByRole('navigation', { name: 'Contents' }).getByRole('link', { name: /Overview/ })).toBeFocused()
  await expect(details).toBeVisible()
  await details.getByText('Version history', { exact: true }).click()
  await details.getByRole('link', { name: /v1\.0/ }).click()
  await expect(page).toHaveURL(new RegExp(`/versions/${previousTerms}\\?lang=en$`))
  await expect(dialog).toBeHidden()
  await expect(page.getByText('Historical version', { exact: true })).toBeVisible()
})

test('the mobile theme menu follows changes to the system color scheme', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' })
  await page.goto('/legal/terms?lang=en')
  await expect(page.locator('html')).toHaveClass(/light/)
  await page.emulateMedia({ colorScheme: 'dark' })
  await expect(page.locator('html')).toHaveClass(/dark/)
  await expect(page.locator('meta[name="theme-color"]').first()).toHaveAttribute('content', '#020817')
  const menu = page.getByRole('button', { name: 'Reading menu' })
  await menu.click()
  await page.getByRole('menuitem', { name: 'Use light theme' }).click()
  await expect(page.locator('html')).toHaveClass(/light/)
  await page.reload()
  await expect(page.locator('html')).toHaveClass(/light/)
})
