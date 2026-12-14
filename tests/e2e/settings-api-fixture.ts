import { expect, type Page, type Route } from '../../web/node_modules/@playwright/test'
import type { AuthSettings, PublicAuthSettings } from '../../web/src/api/auth-settings'
import type { SiteSettings } from '../../web/src/api/site-settings'
import type { SettingsDocument, FeatureSettingsValues, PageSettingsValues } from '../../web/src/api/workspace-settings'
import { defaultAuditDraft } from '../../web/src/features/feature-settings/audit-draft'
import { mockWorkspaceSession } from './workspace-fixture'

export const updatedAt = '2026-01-01T00:00:00Z'
export const auditGroupId = 'grp_' + '1'.repeat(32)
export const unavailable = (route: Route) => route.fulfill({
  status: 503,
  json: { error: { code: 'identity.unavailable', message: 'Service unavailable' } },
})
export const platform = (route: Route, data: unknown) => route.fulfill({ json: { code: 200, data } })

export function settingsRecord(input: unknown): Record<string, unknown> {
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw new Error('Expected a settings object')
  return Object.fromEntries(Object.entries(input))
}

export async function mockSettings(page: Page, permissions: string[] = []) {
  return mockWorkspaceSession(page, 'management', ['security.settings.manage', ...permissions])
}

export async function mockRevisioned<T extends { revision: number }>(
  page: Page,
  path: string,
  initial: T,
  write: (snapshot: T, payload: unknown) => T,
) {
  let saved = initial
  let failing = false
  const writes: unknown[] = []
  await page.route(`**/api/admin/v1${path}`, (route) => {
    const request = route.request()
    if (request.method() === 'PATCH') {
      const payload: unknown = request.postDataJSON()
      writes.push(payload)
      expect(request.headers()['if-match']).toBe(`"${saved.revision}"`)
      expect(request.headers()['x-csrf-token']).toBe('fixture-csrf')
      if (failing) return unavailable(route)
      saved = { ...write(saved, payload), revision: saved.revision + 1 }
    }
    return route.fulfill({ json: saved })
  })
  return { current: () => saved, fail: (value: boolean) => { failing = value }, writes }
}

export const defaultAuth: AuthSettings = {
  revision: 1, registration_enabled: true, verification_required: true,
  recovery_enabled: false, allowed_domains: [], enabled_providers: [],
  default_user_concurrency: 4, default_user_rpm: 60,
  default_customer_concurrency: 4, default_customer_rpm: 60, gift_usd: '0',
}

export const defaultSite: SiteSettings = {
  revision: 1, name: 'Fixture Gateway', subtitle: '', support: '', endpoint: '',
  logo_url: null, logo_width: null, logo_height: null, updated_at: updatedAt,
}

export async function mockWebsiteSettings(page: Page) {
  await mockSettings(page, ['usage.read'])
  const auth = await mockRevisioned(page, '/auth/settings', defaultAuth, (snapshot, payload) => ({
    ...snapshot,
    ...settingsRecord(payload),
  }))
  const site = await mockRevisioned(page, '/site-settings', defaultSite, (snapshot, payload) => ({
    ...snapshot,
    ...settingsRecord(payload),
  }))
  await page.route('**/api/v1/site-settings', (route) => route.fulfill({ json: site.current() }))
  await page.route('**/api/v1/auth/registration-policy', (route) => {
    const values = auth.current()
    const policy: PublicAuthSettings = {
      revision: values.revision,
      registration_enabled: values.registration_enabled,
      verification_required: values.verification_required,
      recovery_enabled: values.recovery_enabled,
      mail_available: true,
      oauth_available: ['github', 'google', 'linuxdo'],
      oauth_providers: values.enabled_providers,
      consent: { kind: 'disabled' },
    }
    return route.fulfill({ json: policy })
  })
  return { auth, site }
}

export function mockIntegration<T>(page: Page, resource: 'mail' | 'payment', values: T) {
  return mockRevisioned(page, `/settings/integrations/${resource}`, { revision: 1, values, hasSecrets: {} }, (snapshot, payload) => {
    if (!payload || typeof payload !== 'object' || !('values' in payload) || !('secrets' in payload))
      throw new Error('Missing integration fields')
    const hasSecrets = Object.fromEntries(Object.entries(settingsRecord(payload.secrets)).map(([key, value]) => [key, Boolean(value)]))
    return { ...snapshot, values: { ...snapshot.values, ...settingsRecord(payload.values) }, hasSecrets }
  })
}

export async function mockFeatureSettings(page: Page) {
  await mockSettings(page, ['provider_accounts.read', 'identity.users.read'])
  await page.route('**/api/admin/account-groups?*', (route) => platform(route, {
    items: [{ id: auditGroupId, name: 'OpenAI Standard', providerCounts: { openai: 1 }, enabled: true, visibility: 'public', memberCount: 1 }],
    page: { page: 1, pageSize: 200, total: 1, totalPages: 1 }, configRevision: 1,
  }))
  await page.route('**/api/admin/proxies?*', (route) => platform(route, { items: [], page: { page: 1, pageSize: 200, total: 0, totalPages: 1 } }))
  await page.route('**/api/admin/v1/users?*', (route) => route.fulfill({ json: { items: [], total: 0 } }))
  const snapshot: SettingsDocument<FeatureSettingsValues> & { credentials_revision: number; has_audit_secrets: Record<string, boolean> } = {
    revision: 1,
    credentials_revision: 1,
    has_audit_secrets: {},
    updated_at: updatedAt,
    values: {
      audit: {
        ...defaultAuditDraft,
        shared: { ...defaultAuditDraft.shared, retries: '2', sampleRate: '100', hitRetentionDays: '30', nonHitRetentionDays: '1' },
        content: { ...defaultAuditDraft.content, maxOutputChars: '12000' },
      },
      referral: { enabled: false, rate: '10', freezeHours: '0', eligibilityDays: '30', cap: '0', overrides: [] },
    },
  }
  return mockRevisioned(page, '/workspace/settings/features', snapshot, (saved, payload) => {
    if (!payload || typeof payload !== 'object' || !('values' in payload) || !('audit_secrets' in payload) || !('credentials_revision' in payload))
      throw new Error('Missing features fields')
    expect(payload.credentials_revision).toBe(saved.credentials_revision)
    const flags = Object.fromEntries(Object.entries(settingsRecord(payload.audit_secrets)).map(([key, value]) => [key, Boolean(value)]))
    return {
      ...saved,
      values: { ...saved.values, ...settingsRecord(payload.values) },
      credentials_revision: Object.keys(flags).length ? saved.credentials_revision + 1 : saved.credentials_revision,
      has_audit_secrets: { ...saved.has_audit_secrets, ...flags },
    }
  })
}

export async function mockPageSettings(page: Page, audience: 'management' | 'customer' = 'management') {
  if (audience === 'management') await mockSettings(page, ['provider_accounts.read'])
  else await mockWorkspaceSession(page, 'customer')
  const snapshot: SettingsDocument<PageSettingsValues> = {
    revision: 1, updated_at: updatedAt,
    values: {
      channelStatusEnabled: true,
      lotteryEnabled: false,
      monitoring: {
        version: 1,
        thresholds: { samples: '50', errorWarning: '5', errorCritical: '10', ttftTarget: '500', ttftWarning: '1000', ttftCritical: '2000', cacheWarning: '50', cacheCritical: '25' },
        groupIds: [],
        ignoredErrors: [],
      },
    },
  }
  const settings = await mockRevisioned(page, '/workspace/settings/pages', snapshot, (saved, payload) => {
    if (!payload || typeof payload !== 'object' || !('values' in payload)) throw new Error('Missing page settings')
    return { ...saved, values: { ...saved.values, ...settingsRecord(payload.values) } }
  })
  await page.route('**/workspace/visibility', (route) => route.fulfill({ json: {
    recharge: true, securityAudit: false, referral: false, channelStatus: true, lottery: audience === 'customer' || settings.current().values.lotteryEnabled,
  } }))
  return settings
}
