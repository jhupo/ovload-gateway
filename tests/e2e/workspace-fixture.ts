import type { Page } from '../../web/node_modules/@playwright/test'
import type { Audience, IdentitySession } from '../../web/src/api/types'

const loggedAt = '2026-01-01T00:00:00Z'

export async function mockWorkspaceSession(
  page: Page,
  audience: Audience,
  permissions: string[] = [],
  locale: 'en' | 'zh' = 'en'
) {
  const customer = audience === 'customer'
  const api = customer ? '/api/v1' : '/api/admin/v1'
  const session: IdentitySession = {
    id: `fixture-${audience}`,
    audience,
    tenant_id: customer ? 'fixture-tenant' : null,
    user_id: customer ? 'fixture-user' : null,
    principal_id: customer ? null : 'fixture-principal',
    expires_at: '2099-01-01T00:00:00Z',
    csrf_token: 'fixture-csrf',
  }
  await page.addInitScript(({ audience, locale }) => {
    localStorage.setItem('i18nextLng', locale)
    localStorage.setItem('ovload.last-audience', audience)
  }, { audience, locale })
  await page.route(`**${api}/session`, (route) => route.fulfill({ json: session }))
  const profile = {
    status: 'active',
    revision: 1,
    created_at: loggedAt,
    updated_at: loggedAt,
  }
  await page.route(`**${api}/profile`, (route) => route.fulfill({
    json: customer
      ? {
          ...profile,
          id: session.user_id,
          tenant_id: session.tenant_id,
          email: 'customer@example.invalid',
          display_name: 'Fixture customer',
          max_concurrency: 4,
          requests_per_minute: 60,
          customer_max_concurrency: 4,
          customer_requests_per_minute: 60,
          email_verified_at: loggedAt,
        }
      : { ...profile, id: session.principal_id, username: 'Fixture operator' },
  }))
  await page.route(`**${api}/profile/avatar`, (route) => route.fulfill({
    json: { revision: 1, has_avatar: false, url: null, width: null, height: null, updated_at: null },
  }))
  await page.route('**/api/v1/site-settings', (route) => route.fulfill({
    json: {
      name: 'Ovload Gateway', subtitle: '', timezone: 'Asia/Shanghai',
      support: '', endpoint: '', revision: 1, logo_url: null,
      logo_width: null, logo_height: null, updated_at: loggedAt,
    },
  }))
  await page.route('**/api/v1/engagement/announcements', (route) => route.fulfill({ json: [] }))
  if (!customer) {
    await page.route(`**${api}/session/permissions`, (route) => route.fulfill({
      json: { items: [{
        ...profile,
        id: 'fixture-grant',
        principal_id: session.principal_id,
        scope: 'platform',
        tenant_id: null,
        permissions,
        expires_at: null,
      }] },
    }))
  }
  await page.route(`**${api}/workspace/visibility`, (route) => route.fulfill({
    json: { channelStatus: true, lottery: true, referral: true, recharge: true, securityAudit: true },
  }))
  return session
}
