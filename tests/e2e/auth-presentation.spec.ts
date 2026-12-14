import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockWorkspaceSession } from './workspace-fixture'

const policy = {
  revision: 1,
  registration_enabled: true,
  verification_required: false,
  recovery_enabled: false,
  mail_available: false,
  oauth_providers: [],
  oauth_available: [],
  consent: { kind: 'disabled' },
}

test.use({
  launchOptions: {
    ignoreDefaultArgs: ['--hide-scrollbars'],
    args: ['--disable-features=OverlayScrollbar'],
  },
})

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (!localStorage.getItem('i18nextLng')) localStorage.setItem('i18nextLng', 'en')
  })
  for (const namespace of ['api/v1', 'api/admin/v1']) {
    await page.route(url => url.pathname.startsWith('/' + namespace + '/'), route =>
      route.fulfill({ status: 401, json: { error: { code: 'identity.unauthorized' } } })
    )
  }
  await page.route('**/auth/security-policy', route =>
    route.fulfill({ json: { humanVerification: false } })
  )
  await page.route('**/auth/registration-policy', route =>
    route.fulfill({ json: policy })
  )
})

test('signed-out visitors enter sign-in from the site root', async ({ page }) => {
  const checks: string[] = []
  let release = () => {}
  const held = new Promise<void>(resolve => { release = resolve })
  await page.route('**/session', async route => {
    checks.push(new URL(route.request().url()).pathname)
    await held
    await route.fallback()
  })
  await page.goto('/')
  await expect(page.locator('.auth-card [role=status]')).toBeVisible()
  release()
  await expect(page).toHaveURL(/\/sign-in$/)
  await expect(page.getByRole('button', { name: 'Sign in', exact: true })).toBeEnabled()
  expect(checks.sort()).toEqual(['/api/admin/v1/session', '/api/v1/session'])
})

for (const audience of ['customer', 'management'] as const) {
  test(`the site root restores the ${audience} workspace`, async ({ page }) => {
    await page.route('**/api/**', route => route.fulfill({ status: 503, json: { error: { code: 'identity.unavailable' } } }))
    await mockWorkspaceSession(page, audience, ['usage.read'])
    await page.goto('/')
    await expect(page).toHaveURL(audience === 'customer' ? /\/user\/dashboard$/ : /\/dashboard$/)
  })
}

test('theme and language preferences survive reload', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'light' })
  await page.goto('/sign-in')
  await expect(page.locator('html')).toHaveClass(/light/)
  await page.locator('input[name=login]').fill('reader')
  await page.getByRole('button', { name: 'Sign in', exact: true }).click()
  await expect(page.locator('input[name=password]')).toHaveAttribute('aria-invalid', 'true')
  await page.getByRole('button', { name: 'Language' }).click()
  await page.getByRole('menuitem', { name: '中文', exact: true }).click()
  await expect(page.locator('[data-sonner-toast][data-type="error"]:not([data-removed="true"])').getByText('请输入您的密码。', { exact: true })).toBeVisible()
  await expect(page.locator('input[name=login]')).toHaveValue('reader')
  await page.getByRole('button', { name: '切换主题' }).click()
  await expect(page.locator('html')).toHaveClass(/dark/)

  await page.reload()
  await expect(page.locator('html')).toHaveClass(/dark/)
  await expect(page.getByRole('button', { name: '语言' })).toBeVisible()
})

test('the standalone verification page has one title and returns to sign-in', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 568 })
  await page.goto('/otp')
  await expect(page.locator('label[for=resend-email]')).toBeVisible()
  await expect(page.getByRole('textbox', { name: 'Email', exact: true })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Verify your email', level: 1 })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Verify your email' })).toHaveCount(1)
  await page.getByRole('button', { name: 'Sign in', exact: true }).click()
  await expect(page).toHaveURL(/\/sign-in$/)
})

test('sign-in, password recovery, and registration keep the same horizontal position', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 500 })
  await page.route('**/auth/registration-policy', route => route.fulfill({
    json: {
      ...policy,
      recovery_enabled: true,
      mail_available: true,
      oauth_providers: ['github', 'google', 'linuxdo'],
      oauth_available: ['github', 'google', 'linuxdo'],
    },
  }))

  const frame = () => page.locator('.auth-surface').evaluate(surface => {
    const root = document.documentElement
    const { left, right } = surface.getBoundingClientRect()
    return { left, right, scrolls: root.scrollHeight > root.clientHeight }
  })

  await page.goto('/sign-in')
  await expect(page.getByRole('button', { name: 'Linux.do', exact: true })).toBeVisible()
  const signIn = await frame()
  expect(signIn.scrolls).toBe(true)

  await page.getByRole('link', { name: /Forgot password/i }).click()
  await expect(page).toHaveURL(/\/forgot-password$/)
  await expect.poll(frame).toEqual({ ...signIn, scrolls: false })

  await page.getByRole('link', { name: 'Sign in', exact: true }).click()
  await expect(page).toHaveURL(/\/sign-in$/)
  await page.getByRole('link', { name: 'Register', exact: true }).click()
  await expect(page).toHaveURL(/\/sign-up$/)
  await expect(page.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled()
  await expect.poll(frame).toEqual(signIn)
})

for (const theme of ['light', 'dark'] as const) {
  for (const width of [320, 375, 1440]) {
    test(`auth presentation ${theme} ${width}px`, async ({ page }, testInfo) => {
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 812 })
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' })
      const errors: string[] = []
      page.on('pageerror', error => errors.push(error.message))
      await page.goto('/sign-in')

      const email = page.getByRole('textbox', { name: 'Email or username', exact: true })
      const password = page.getByLabel('Password', { exact: true })
      const signIn = page.getByRole('button', { name: 'Sign in', exact: true })
      await expect(page.locator('html')).toHaveClass(new RegExp(theme))
      await expect(signIn).toBeEnabled()
      await expect(page.getByRole('button', { name: 'Google', exact: true })).toHaveCount(0)
      await expect(page.getByRole('link', { name: /Forgot password/i })).toBeVisible()
      expect((await signIn.boundingBox())?.height).toBeGreaterThanOrEqual(44)
      await page.screenshot({ path: testInfo.outputPath('sign-in.png'), fullPage: true })

      await signIn.click()
      await expect(email).toHaveAttribute('aria-invalid', 'true')
      await expect(email).toBeFocused()
      await email.fill('reader@example.invalid')
      await password.fill('example-password')
      await expect(email).not.toHaveAttribute('aria-invalid', 'true')
      await expect(password).not.toHaveAttribute('aria-invalid', 'true')
      expect(await page.evaluate(() =>
        document.documentElement.scrollWidth <= document.documentElement.clientWidth
      )).toBe(true)

      await page.getByRole('button', { name: 'Toggle theme' }).click()
      await expect(page.locator('html')).toHaveClass(new RegExp(theme === 'dark' ? 'light' : 'dark'))
      await expect(email).toHaveValue('reader@example.invalid')
      await expect(password).toHaveValue('example-password')
      await page.getByRole('link', { name: 'Register', exact: true }).click()
      await expect(page).toHaveURL(/\/sign-up$/)
      await expect(page.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled()
      expect(await page.evaluate(() =>
        document.documentElement.scrollWidth <= document.documentElement.clientWidth
      )).toBe(true)
      await page.screenshot({ path: testInfo.outputPath('sign-up.png'), fullPage: true })
      expect(errors).toEqual([])
    })
  }
}

test('blocks password and quick login until policy retry and agreement review', async ({ page }) => {
  let releasePolicy = () => {}
  const firstPolicy = new Promise<void>(resolve => { releasePolicy = resolve })
  let reads = 0
  let policyMode: 'pending' | 'retry' | 'changed' = 'pending'
  let sessions = 0
  const oauthRequests: unknown[] = []
  const setId = '00000000-0000-4000-8000-000000000001'
  const releaseId = '00000000-0000-4000-8000-000000000002'
  const customerReturnTo = '/user/usage?model=example#requests'
  await page.route('**/auth/registration-policy', async route => {
    const mode = policyMode
    if (mode === 'pending') {
      reads += 1
      await firstPolicy
      await route.fulfill({ status: 503, json: { error: { code: 'identity.unavailable' } } })
      return
    }
    await route.fulfill({
      json: {
        ...policy,
        revision: mode === 'changed' ? 2 : 1,
        oauth_providers: ['google'],
        oauth_available: ['google'],
        consent: mode === 'changed'
          ? { kind: 'required', set_id: setId, documents: [
              { slug: 'terms', release_id: releaseId, titles: { zh: '服务条款', en: 'Terms of service' } },
            ] }
          : policy.consent,
      },
    })
  })
  await page.route('**/auth/sessions', route => {
    sessions += 1
    policyMode = 'changed'
    return route.fulfill({
      status: 409,
      json: { error: { code: 'identity.agreement_changed' } },
    })
  })
  await page.route('**/auth/oauth/google/start', route => {
    oauthRequests.push(route.request().postDataJSON())
    return route.fulfill({
      json: {
        authorization_url: '/sign-in?agreementChanged=true&returnTo=' + encodeURIComponent(customerReturnTo),
      },
    })
  })

  await page.goto('/sign-in?returnTo=' + encodeURIComponent(customerReturnTo))
  const signIn = page.getByRole('button', { name: 'Sign in', exact: true })
  const google = page.getByRole('button', { name: 'Google', exact: true })
  const password = page.getByLabel('Password', { exact: true })
  await page.getByRole('textbox', { name: 'Email or username', exact: true }).fill('reader@example.invalid')
  await password.fill('example-password')
  await expect.poll(() => reads).toBeGreaterThan(0)
  await expect(signIn).toBeDisabled()
  await expect(google).toHaveCount(0)
  await password.press('Enter')
  expect(sessions).toBe(0)

  policyMode = 'retry'
  releasePolicy()
  await expect(page.locator('[data-sonner-toast][data-type="error"]:not([data-removed="true"])')).toContainText('Sign-in settings could not be loaded.')
  await expect(signIn).toBeDisabled()
  await page.getByRole('button', { name: 'Reload sign-in settings' }).click()
  await expect(signIn).toBeEnabled()
  await expect(google).toBeEnabled()
  await password.press('Enter')
  await expect(page.locator('[data-sonner-toast][data-type="error"]:not([data-removed="true"])')).toHaveText(/The sign-in terms have changed/)
  expect(sessions).toBe(1)
  await expect(signIn).toBeDisabled()
  await expect(google).toBeDisabled()
  await expect(page.getByRole('checkbox')).not.toBeChecked()
  await expect(page.getByRole('link', { name: 'Terms of service' })).toHaveAttribute('href', new RegExp(`/legal/terms/versions/${releaseId}\\?lang=en`))
  await page.getByRole('checkbox').check()
  await google.click()
  await expect(page).toHaveURL(/agreementChanged=true/)
  await expect(page.locator('[data-sonner-toast][data-type="error"]:not([data-removed="true"])')).toHaveText(/The sign-in terms have changed/)
  await expect(page.getByRole('checkbox')).not.toBeChecked()
  expect(oauthRequests).toEqual([{ consent: { set_id: setId, locale: 'en' }, return_to: customerReturnTo }])
})

test('keeps a gated route open when workspace settings fail to load', async ({ page }) => {
  const flags = { channelStatus: false, lottery: false, referral: false, recharge: true, securityAudit: false }
  const session = {
    id: 'fixture-session',
    audience: 'customer',
    tenant_id: 'fixture-tenant',
    user_id: 'fixture-user',
    principal_id: null,
    expires_at: '2099-01-01T00:00:00Z',
    csrf_token: 'fixture-csrf',
  }
  await page.route('**/api/v1/**', route =>
    route.fulfill({ status: 503, json: { error: { code: 'identity.unavailable' } } })
  )
  await page.route('**/api/v1/session', route => route.fulfill({ json: session }))
  await page.route('**/api/v1/profile', route => route.fulfill({
    json: {
      id: session.user_id,
      tenant_id: session.tenant_id,
      email: 'reader@example.invalid',
      display_name: 'Fixture user',
      revision: 1,
    },
  }))
  let reads = 0
  let visibility: 'failed' | 'invalid' | 'closed' = 'failed'
  await page.route('**/workspace/visibility', route => {
    reads += 1
    if (visibility === 'failed') return route.fulfill({ status: 503, json: { error: { code: 'identity.unavailable' } } })
    if (visibility === 'invalid') return route.fulfill({ json: {} })
    return route.fulfill({ json: flags })
  })
  await page.goto('/user/lottery')
  const retry = page.getByRole('button', { name: 'Retry', exact: true })
  await expect(retry).toBeVisible()
  await expect(page).toHaveURL(/\/user\/lottery$/)
  visibility = 'invalid'
  const initialReads = reads
  await retry.click()
  await expect.poll(() => reads).toBeGreaterThan(initialReads)
  await expect(retry).toBeEnabled()
  await expect(page).toHaveURL(/\/user\/lottery$/)
  visibility = 'closed'
  await retry.click()
  await expect(page).toHaveURL(/\/user\/dashboard$/)
})

test('renders the forbidden page for a management route outside the current grants', async ({ page }) => {
  const principalId = 'fixture-operator'
  await page.route('**/api/admin/v1/session', route => route.fulfill({
    json: {
      id: 'fixture-session',
      audience: 'management',
      tenant_id: null,
      user_id: null,
      principal_id: principalId,
      expires_at: '2099-01-01T00:00:00Z',
      csrf_token: 'fixture-csrf',
    },
  }))
  await page.route('**/api/admin/v1/profile', route =>
    route.fulfill({ json: { id: principalId, username: 'fixture-operator' } })
  )
  await page.route('**/api/admin/v1/session/permissions', route =>
    route.fulfill({ json: { items: [] } })
  )
  await page.goto('/accounts')
  await expect(page).toHaveURL(/\/accounts(?:\?|$)/)
  await expect(page.getByRole('heading', { name: '403', exact: true })).toBeVisible()
  await expect(page.getByText('Access Forbidden')).toBeVisible()
})


test('password recovery retries settings, preserves input and completes the manual flow', async ({ page }) => {
  let enabled = false
  await page.route('**/auth/registration-policy', route => enabled
    ? route.fulfill({ json: { ...policy, recovery_enabled: true, mail_available: true } })
    : route.fulfill({ status: 503, json: { error: { code: 'identity.unavailable' } } })
  )
  const requests: string[] = []
  await page.route('**/auth/password-reset**', route => {
    requests.push(new URL(route.request().url()).pathname)
    return route.fulfill({ status: 204 })
  })
  await page.goto('/forgot-password')
  const email = page.locator('#recovery-email')
  await email.fill('reader@example.invalid')
  await expect(page.locator('[data-sonner-toast][data-type="error"]:not([data-removed="true"])')).toBeVisible()
  enabled = true
  await page.getByRole('button', { name: 'Retry' }).click()
  await expect(email).toHaveValue('reader@example.invalid')
  await page.getByRole('button', { name: 'Send reset link' }).click()
  await expect(page).toHaveURL(/#sent$/)
  await expect(page.getByRole('button', { name: /Resend reset email/ })).toBeDisabled()
  await page.reload()
  await expect(page.getByRole('heading', { name: 'Check your inbox' })).toBeVisible()
  await expect(email).toHaveValue('')
  await page.getByRole('link', { name: 'Enter reset token' }).click()
  await expect(page).toHaveURL(/#confirm$/)
  await page.locator('#recovery-token').fill('a'.repeat(43))
  await page.locator('#recovery-password').fill('example-password')
  await page.getByRole('button', { name: 'Reset password' }).click()
  await expect(page.getByRole('heading', { name: 'Password reset complete' })).toBeVisible()
  expect(requests).toEqual(['/api/v1/auth/password-reset', '/api/v1/auth/password-reset/confirm'])
  await page.getByRole('link', { name: 'Sign in' }).click()
  await expect(page).toHaveURL(/\/sign-in$/)
})

test('reset links bind the current token and remove it on success', async ({ page }) => {
  await page.route('**/auth/registration-policy', route => route.fulfill({
    json: { ...policy, recovery_enabled: true, mail_available: true },
  }))
  let currentToken = false
  await page.route('**/auth/password-reset/confirm', route => {
    currentToken = route.request().postDataJSON().token === 'b'.repeat(43)
    return route.fulfill({ status: 204 })
  })
  await page.goto('/forgot-password#confirm&token=' + 'a'.repeat(43))
  const password = page.locator('#recovery-password')
  await password.fill('first-password')
  await page.evaluate(() => { location.hash = 'confirm&token=' + 'b'.repeat(43) })
  await expect(password).toHaveValue('')
  await expect(page.locator('#recovery-token')).toHaveCount(0)
  await password.fill('other-password')
  await page.getByRole('button', { name: 'Reset password' }).click()
  await expect(page).toHaveURL(/\/forgot-password#complete$/)
  expect(currentToken).toBe(true)
})
