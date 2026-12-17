import { expect, test } from '../../web/node_modules/@playwright/test'

const policy = {
  revision: 1,
  registration_enabled: true,
  verification_required: true,
  recovery_enabled: false,
  mail_available: true,
  oauth_providers: [],
  oauth_available: [],
  consent: { kind: 'disabled' },
}

const requiredConsent = {
  kind: 'required',
  set_id: '00000000-0000-4000-8000-000000000001',
  documents: [
    { slug: 'terms', titles: { en: 'Terms of Service', zh: '服务条款' } },
    { slug: 'usage', titles: { en: 'Usage Policy', zh: '使用政策' } },
    { slug: 'regions', titles: { en: 'Supported Countries and Regions', zh: '支持的国家和地区' } },
    { slug: 'service', titles: { en: 'Service-Specific Terms', zh: '服务专用条款' } },
  ].map((doc, index) => ({ ...doc, release_id: `00000000-0000-4000-8000-00000000000${index + 2}` })),
}

test.beforeEach(async ({ page }) => {
  await page.route('**/api/v1/auth/registration-policy', route =>
    route.fulfill({ json: policy })
  )
  await page.route('**/api/v1/auth/security-policy', route =>
    route.fulfill({ json: { humanVerification: false, siteKey: '' } })
  )
  await page.route('**/api/v1/auth/registrations', route =>
    route.fulfill({ status: 204 })
  )
  await page.route('**/api/v1/auth/registrations/verify', route =>
    route.fulfill({ status: 204 })
  )
  await page.route('**/api/**/session', route =>
    route.fulfill({ status: 401, json: { error: { code: 'identity.unauthorized' } } })
  )
})

test('320px English registration aligns the form and single terms link', async ({ page }, testInfo) => {
  await page.route('**/api/v1/auth/registration-policy', route => route.fulfill({
    json: {
      ...policy,
      consent: requiredConsent,
    },
  }))
  await page.setViewportSize({ width: 320, height: 568 })
  await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' })
  await page.addInitScript(() => localStorage.setItem('i18nextLng', 'en'))
  await page.goto('/sign-up')
  const title = page.getByRole('heading', { name: 'Create an account', level: 1 })
  const email = page.getByRole('textbox', { name: 'Email', exact: true })
  const language = page.getByRole('button', { name: 'Language', exact: true })
  const brand = page.locator('.auth-brand')
  const checkbox = page.getByRole('checkbox')
  const submit = page.getByRole('button', { name: 'Continue', exact: true })
  await expect(checkbox).toBeVisible()
  await expect(submit).toBeDisabled()
  await expect(submit).toBeInViewport({ ratio: 1 })
  const [titleBox, emailBox, languageBox, brandBox, checkboxBox] = await Promise.all([
    title.boundingBox(), email.boundingBox(), language.boundingBox(), brand.boundingBox(), checkbox.boundingBox(),
  ])
  if (!titleBox || !emailBox || !languageBox || !brandBox || !checkboxBox) {
    throw new Error('Registration layout is missing a visible element')
  }
  expect(titleBox.x).toBeCloseTo(emailBox.x, 0)
  expect(brandBox.x).toBeCloseTo(emailBox.x, 0)
  expect(languageBox.x + languageBox.width).toBeCloseTo(emailBox.x + emailBox.width, 0)
  expect(languageBox.height).toBeGreaterThanOrEqual(44)
  const link = page.getByRole('link', { name: 'Terms of Service', exact: true })
  await expect(link).toBeInViewport({ ratio: 1 })
  await expect(page.locator('form a[href*="/legal/"]')).toHaveCount(1)
  const linkBox = await link.boundingBox()
  if (!linkBox) throw new Error('Missing layout for service terms link')
  expect(linkBox.x).toBeGreaterThanOrEqual(checkboxBox.x + checkboxBox.width)
  expect(linkBox.x + linkBox.width).toBeLessThanOrEqual(emailBox.x + emailBox.width)
  await page.getByRole('checkbox').check()
  await expect(checkbox).toBeChecked()
  await expect(submit).toBeEnabled()
  expect(await page.evaluate(() =>
    document.documentElement.scrollWidth <= document.documentElement.clientWidth
  )).toBe(true)
  await page.screenshot({ path: testInfo.outputPath('registration-320-required-terms.png') })
})

test.describe('three OAuth providers on a small phone', () => {
  test.use({ viewport: { width: 320, height: 568 }, isMobile: true, hasTouch: true })
  const scenarios = [
    { path: '/sign-in', locale: 'en', theme: 'light', provider: 'github', label: 'GitHub' },
    { path: '/sign-in', locale: 'zh', theme: 'dark', provider: 'google', label: 'Google' },
    { path: '/sign-up', locale: 'en', theme: 'light', provider: 'linuxdo', label: 'Linux.do' },
    { path: '/sign-up', locale: 'zh', theme: 'dark', provider: 'github', label: 'GitHub' },
  ] as const

  for (const { path, locale, theme, provider, label } of scenarios) {
    test(`${path} ${locale} ${theme} fits all providers and sends consent`, async ({ page }, testInfo) => {
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' })
      await page.addInitScript(language => localStorage.setItem('i18nextLng', language), locale)
      const providers = ['google', 'github', 'linuxdo']
      await page.route('**/auth/registration-policy', route => route.fulfill({
        json: { ...policy, oauth_providers: providers, oauth_available: providers, consent: requiredConsent },
      }))
      await page.route('**/auth/oauth/*/start', route => route.fulfill({
        json: { authorization_url: '/sign-in' },
      }))

      await page.goto(path)
      await expect(page.locator('html')).toHaveClass(new RegExp(theme))
      await expect(page.locator('form a[href*="/legal/"]')).toHaveCount(1)
      await expect(page.getByRole('link', {
        name: locale === 'zh' ? '服务条款' : 'Terms of Service', exact: true,
      })).toBeVisible()
      if (path === '/sign-in') {
        const links = page.locator('form a[href*="/legal/"]')
        await expect(links).toHaveCount(1)
        await expect(links).toHaveText(requiredConsent.documents[0].titles[locale])
      }
      const buttons = ['Google', 'GitHub', 'Linux.do'].map(name => page.getByRole('button', { name, exact: true }))
      await expect(buttons[0]).toBeVisible()
      await page.evaluate(() => document.fonts.ready)
      for (const button of buttons) {
        await expect(button).toBeDisabled()
        const labelHeight = await button.locator('span').evaluate(label => ({
          height: label.getBoundingClientRect().height,
          line: Number.parseFloat(getComputedStyle(label).lineHeight),
        }))
        expect(labelHeight.height).toBeLessThanOrEqual(labelHeight.line + 1)
      }
      const boxes = await Promise.all(buttons.map(button => button.boundingBox()))
      for (const box of boxes) {
        if (!box) throw new Error('Missing a provider button')
        expect(box.height).toBeGreaterThanOrEqual(44)
        expect(box.x).toBeGreaterThanOrEqual(0)
        expect(box.x + box.width).toBeLessThanOrEqual(320)
        expect(box.y).toBeCloseTo(boxes[0]!.y, 0)
      }
      expect(await page.evaluate(() =>
        document.documentElement.scrollWidth <= document.documentElement.clientWidth
      )).toBe(true)

      await page.getByRole('checkbox').check()
      for (const button of buttons) await expect(button).toBeEnabled()
      await page.screenshot({ path: testInfo.outputPath(`oauth-${path.slice(1)}-${locale}-${theme}.png`), fullPage: true })
      const start = page.waitForRequest(`**/auth/oauth/${provider}/start`)
      await page.getByRole('button', { name: label, exact: true }).tap()
      expect((await start).postDataJSON()).toMatchObject({ consent: { set_id: requiredConsent.set_id, locale } })
    })
  }
})

for (const theme of ['light', 'dark'] as const) {
  for (const mobile of [false, true]) {
    test(`registration ${theme} ${mobile ? 'mobile' : 'desktop'}`, async ({ page }, testInfo) => {
      const english = theme === 'light' ? mobile : !mobile
      await page.setViewportSize(mobile ? { width: 375, height: 812 } : { width: 1440, height: 900 })
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' })
      await page.addInitScript(language => localStorage.setItem('i18nextLng', language), english ? 'en' : 'zh')
      await page.goto('/sign-up')
      await expect(page.locator('html')).toHaveClass(new RegExp(theme))
      const email = page.locator('input[name=email]')
      const password = page.locator('input[name=password]')
      const register = page.locator('form button[type=submit]')
      await expect(register).toBeEnabled()
      await register.click()
      await expect(email).toBeFocused()
      await expect(email).toHaveAttribute('aria-invalid', 'true')
      await email.fill('reader@example.invalid')
      await password.fill('example-password')
      await page.screenshot({ path: testInfo.outputPath('registration.png'), mask: [email, password] })
      await register.click()
      await expect(page.getByRole('heading', { name: english ? 'Verify your email' : '验证邮箱' })).toBeVisible()
      const token = page.locator('#registration-token')
      await token.fill('a'.repeat(43))
      await page.locator('#registration-token').press('Enter')
      await expect(page).toHaveURL(/\/sign-in$/)
      await expect(page.locator('input[name=login]')).toBeVisible()
      await expect(password).toHaveValue('')
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth)).toBe(true)
    })
  }
}


test('verification follows the URL and preserves invitation and email when returning', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('i18nextLng', 'en'))
  await page.goto('/sign-up?ref=00012')
  const email = page.locator('input[name=email]')
  const invitation = page.getByLabel('Invitation code (optional)')
  await expect(invitation).toHaveValue('00012')
  await email.fill('reader@example.invalid')
  await page.locator('input[name=password]').fill('example-password')
  await page.getByRole('button', { name: 'Continue' }).click()
  await expect(page).toHaveURL(/ref=00012#verify-email$/)
  await expect(page.getByRole('heading')).toHaveCount(1)
  await expect(page).toHaveTitle(/Verify your email/)
  await page.getByRole('button', { name: 'Back to registration' }).click()
  await expect(page).toHaveURL(/sign-up\?ref=00012$/)
  await expect(email).toHaveValue('reader@example.invalid')
  await expect(invitation).toHaveValue('00012')
  await expect(page.locator('input[name=password]')).toHaveValue('')
  await page.reload()
  await expect(invitation).toHaveValue('00012')
  await page.evaluate(() => { location.hash = 'verify-email' })
  await expect(page.locator('#registration-token')).toBeVisible()
  await page.locator('#resend-email').fill('invalid')
  await page.locator('#resend-email').press('Enter')
  await expect(page.locator('#resend-email')).toHaveAttribute('aria-invalid', 'true')
  await page.goBack()
  await expect(invitation).toHaveValue('00012')
})

for (const path of ['/sign-in', '/sign-up']) {
  test(`${path} centers the mobile card while its single terms link loads`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 752 })
    await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
    await page.addInitScript(() => localStorage.setItem('i18nextLng', 'zh'))
    let release = () => {}
    const held = new Promise<void>(resolve => { release = resolve })
    await page.route('**/auth/registration-policy', async route => {
      await held
      await route.fulfill({ json: { ...policy, consent: requiredConsent } })
    })
    await page.goto(path)
    const card = page.locator('.auth-card')
    const first = page.locator('input[data-slot=input]').first()
    await expect(first).toBeVisible()
    await page.evaluate(() => document.fonts.ready)
    const start = await first.boundingBox()
    release()
    await expect(page.getByRole('checkbox')).toBeVisible()
    await expect(page.locator('form a[href*="/legal/"]')).toHaveCount(1)
    const box = await card.boundingBox()
    if (!box || !start) throw new Error('Missing auth layout')
    expect(box.y + box.height / 2).toBeCloseTo(376, 0)
    expect(box.width).toBeLessThanOrEqual(352)
    expect((await first.boundingBox())?.y).toBeCloseTo(start.y, 0)
    await page.setViewportSize({ width: 390, height: 355 })
    await expect(page.locator('.auth-header')).toBeInViewport()
    await page.locator('button[type=submit]').scrollIntoViewIfNeeded()
    await expect(page.locator('button[type=submit]')).toBeInViewport({ ratio: 1 })
  })
}
