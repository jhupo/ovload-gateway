import { seedIdentitySession } from '@/test-utils/identity-session'
import { useState } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { render } from 'vitest-browser-react'
import { page, userEvent } from 'vitest/browser'
import type { CustomerProfile, IdentitySession } from '@/api/types'
import i18n from '@/i18n'
import { useIdentitySession } from '@/stores/identity-session'
import { SettingsActionTargetContext } from '../action-target'
import { ProfileForm } from './profile-form'

const notices = vi.hoisted(() => ({ error: vi.fn(), success: vi.fn(), dismiss: vi.fn() }))
vi.mock('sonner', () => ({ toast: notices }))
vi.mock('@tanstack/react-router', () => ({
  useBlocker: () => ({ status: 'idle' }),
}))
vi.mock('./profile-summary', () => ({ ProfileSummary: () => null }))

const session: IdentitySession = {
  id: 'synthetic-session',
  audience: 'customer',
  tenant_id: 'synthetic-tenant',
  user_id: 'synthetic-user',
  principal_id: null,
  expires_at: '2099-01-01T00:00:00Z',
  csrf_token: 'synthetic-csrf',
}
const profile: CustomerProfile = {
  id: 'synthetic-user',
  tenant_id: 'synthetic-tenant',
  display_name: 'Synthetic customer',
  email: 'synthetic@example.invalid',
  status: 'active',
  revision: 1,
  created_at: '2026-01-01T00:00:00Z',
  updated_at: '2026-01-01T00:00:00Z',
  max_concurrency: 4,
  requests_per_minute: 60,
  customer_max_concurrency: 4,
  customer_requests_per_minute: 60,
  email_verified_at: null,
}
function ProfileWithActions() {
  const [target, setTarget] = useState<HTMLDivElement | null>(null)
  return (
    <SettingsActionTargetContext value={target}>
      <div ref={setTarget} data-testid='profile-actions' />
      <ProfileForm />
    </SettingsActionTargetContext>
  )
}

async function screen(withActions = false) {
  return render(withActions ? <ProfileWithActions /> : <ProfileForm />)
}

describe('profile editing', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    seedIdentitySession(session)
    useIdentitySession.getState().setProfile(profile)
    vi.stubGlobal(
      'fetch',
      vi.fn(() =>
        Promise.resolve(
          Response.json({ ...profile, display_name: 'Refreshed name' })
        )
      )
    )
  })
  afterEach(() => {
    vi.unstubAllGlobals()
    useIdentitySession.getState().clear()
  })

  it('keeps nickname and password drafts when an owned profile refresh completes', async () => {
    const view = await screen()
    await userEvent.fill(
      view.getByLabelText('Display name'),
      'Unsaved nickname'
    )
    await userEvent.fill(
      view.getByLabelText('Current password', { exact: true }),
      'synthetic-current'
    )
    await userEvent.fill(
      view.getByLabelText('New password', { exact: true }),
      'synthetic-new-password'
    )
    await userEvent.fill(
      view.getByLabelText('Confirm password', { exact: true }),
      'synthetic-new-password'
    )
    await useIdentitySession.getState().refreshProfile()
    await expect.element(view.getByLabelText('Display name')).toBeEnabled()
    await expect
      .element(view.getByLabelText('Display name'))
      .toHaveValue('Unsaved nickname')
    await expect
      .element(view.getByLabelText('Current password', { exact: true }))
      .toHaveValue('synthetic-current')
    await expect
      .element(view.getByLabelText('New password', { exact: true }))
      .toHaveValue('synthetic-new-password')
    await expect
      .element(view.getByLabelText('Confirm password', { exact: true }))
      .toHaveValue('synthetic-new-password')
    await expect
      .element(view.getByRole('button', { name: 'Save', exact: true }))
      .toBeEnabled()
  })

  it('follows refreshed profile names when no nickname draft exists', async () => {
    const view = await screen()
    await useIdentitySession.getState().refreshProfile()
    await expect
      .element(view.getByLabelText('Display name'))
      .toHaveValue('Refreshed name')
    await expect
      .element(view.getByRole('button', { name: 'Save', exact: true }))
      .toBeDisabled()
  })

  it('disables profile security writes until an owned profile mutation finishes', async () => {
    let finish!: (response: Response) => void
    vi.stubGlobal(
      'fetch',
      vi.fn((_url: string, options?: RequestInit) =>
        options?.method === 'PATCH'
          ? new Promise<Response>((resolve) => {
              finish = resolve
            })
          : Promise.resolve(Response.json(profile))
      )
    )
    const view = await screen()
    await userEvent.fill(view.getByLabelText('Display name'), 'Saved nickname')
    await userEvent.keyboard('{Enter}')
    await expect.element(view.getByLabelText('Display name')).toBeDisabled()
    await expect
      .element(view.getByRole('button', { name: 'Save', exact: true }))
      .toBeDisabled()
    await expect
      .element(view.getByLabelText('Current password', { exact: true }))
      .toBeDisabled()
    await expect
      .element(view.getByLabelText('New password', { exact: true }))
      .toBeDisabled()
    finish(
      Response.json({ ...profile, display_name: 'Saved nickname', revision: 2 })
    )
    await expect.element(view.getByLabelText('Display name')).toBeEnabled()
    await expect
      .element(view.getByLabelText('Current password', { exact: true }))
      .toBeEnabled()
    await expect
      .element(view.getByRole('button', { name: 'Save', exact: true }))
      .toBeDisabled()
  })

  it('saves the name before changing the password with the new profile revision', async () => {
    const updated = { ...profile, display_name: 'Saved nickname', revision: 2 }
    const fetch = vi.fn(async (_url: string, options?: RequestInit) => {
      if (options?.method === 'PATCH') return Response.json(updated)
      expect(useIdentitySession.getState().profile).toEqual(updated)
      return new Response(null, { status: 204 })
    })
    vi.stubGlobal('fetch', fetch)
    const view = await screen(true)
    await userEvent.fill(view.getByLabelText('Display name'), ' Saved nickname ')
    await userEvent.fill(view.getByLabelText('Current password'), 'synthetic-current')
    await userEvent.fill(view.getByLabelText('New password'), 'synthetic-new-password')
    await userEvent.fill(view.getByLabelText('Confirm password'), 'synthetic-new-password')
    await expect
      .element(view.getByTestId('profile-actions').getByRole('button', { name: 'Save', exact: true }))
      .toBeEnabled()
    await userEvent.keyboard('{Enter}')

    await vi.waitFor(() => expect(useIdentitySession.getState().session).toBeNull())
    expect(fetch.mock.calls.map(([url, options]) => [
      url,
      options?.method,
      new Headers(options?.headers).get('If-Match'),
    ])).toEqual([
      ['/api/v1/profile', 'PATCH', '"1"'],
      ['/api/v1/profile/password-change', 'POST', '"2"'],
    ])
    expect(fetch.mock.calls[0]?.[1]?.body).toBe(JSON.stringify({ display_name: 'Saved nickname' }))
    expect(notices.success.mock.calls).toEqual([
      [i18n.t('identity.saved')],
      [i18n.t('identity.passwordChanged')],
    ])
  })

  it.each([
    ['missing current password', '', 'synthetic-new-password', 'identity.passwordRule'],
    ['short new password', 'synthetic-current', 'short', 'identity.passwordRule'],
    ['new password over 256 bytes', 'synthetic-current', '\u00e9'.repeat(129), 'identity.passwordRule'],
    ['unchanged password', 'synthetic-current', 'synthetic-current', 'identity.passwordUnchanged'],
  ])('shows a toast and does not save for %s', async (_label, current, next, message) => {
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    const view = await screen()
    await expect.element(view.getByText(i18n.t('identity.passwordRule'))).not.toBeInTheDocument()
    await expect
      .element(view.getByRole('button', { name: 'Change password', exact: true }))
      .not.toBeInTheDocument()
    if (current) await userEvent.fill(view.getByLabelText('Current password'), current)
    await userEvent.fill(view.getByLabelText('New password'), next)
    await userEvent.click(view.getByRole('button', { name: 'Save', exact: true }))
    expect(notices.error).toHaveBeenCalledWith(i18n.t(message))
    expect(fetch).not.toHaveBeenCalled()
  })

  it('rejects a whitespace-only display name without sending a request', async () => {
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    const view = await screen()
    const name = view.getByLabelText('Display name')
    await userEvent.fill(name, '   ')
    await userEvent.click(view.getByRole('button', { name: 'Save', exact: true }))
    await expect.element(name).toHaveFocus()
    expect(fetch).not.toHaveBeenCalled()
  })

  it('discards the name, passwords, and mismatch state on confirmed Reset', async () => {
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    const view = await screen(true)
    const actions = view.getByTestId('profile-actions')
    const save = actions.getByRole('button', { name: 'Save', exact: true })
    const reset = actions.getByRole('button', { name: 'Discard changes', exact: true })
    const name = view.getByLabelText('Display name')
    const currentPassword = view.getByLabelText('Current password')
    const newPassword = view.getByLabelText('New password')
    const confirmation = view.getByLabelText('Confirm password')
    await userEvent.fill(name, 'Unsaved nickname')
    await userEvent.fill(currentPassword, 'synthetic-current')
    await userEvent.fill(newPassword, 'synthetic-new-password')
    await userEvent.fill(confirmation, 'synthetic-mismatch')
    await userEvent.click(save)
    await expect.element(confirmation).toHaveAttribute('aria-invalid', 'true')
    expect(notices.error).toHaveBeenCalledWith(i18n.t('identity.passwordMismatch'), {
      id: expect.stringMatching(/-confirmation$/),
    })
    expect(fetch).not.toHaveBeenCalled()

    await userEvent.click(reset)
    await userEvent.click(page.getByRole('alertdialog').getByRole('button', { name: 'Discard changes' }))
    await expect.element(name).toHaveValue(profile.display_name)
    for (const field of [currentPassword, newPassword, confirmation]) {
      await expect.element(field).toHaveValue('')
    }
    await expect.element(confirmation).not.toHaveAttribute('aria-invalid')
    await expect.element(save).toBeDisabled()
    await expect.element(reset).toBeDisabled()
  })

  it('offers management Save and Reset only while password fields have changes', async () => {
    seedIdentitySession({ ...session, audience: 'management', tenant_id: null, user_id: null, principal_id: 'synthetic-operator' })
    useIdentitySession.getState().setProfile({
      id: 'synthetic-operator',
      username: 'operator',
      status: 'active',
      revision: 3,
      created_at: profile.created_at,
      updated_at: profile.updated_at,
    })
    const fetch = vi.fn(async (url: string) =>
      url.endsWith('/password-change')
        ? Response.json({}, { status: 401 })
        : Response.json({})
    )
    vi.stubGlobal('fetch', fetch)
    const view = await screen(true)
    const actions = view.getByTestId('profile-actions')
    const save = actions.getByRole('button', { name: 'Save', exact: true })
    const reset = actions.getByRole('button', { name: 'Discard changes', exact: true })
    await expect.element(view.getByLabelText('Display name')).not.toBeInTheDocument()
    await expect.element(save).toBeDisabled()
    await expect.element(reset).toBeDisabled()
    const currentPassword = view.getByLabelText('Current password')
    const newPassword = view.getByLabelText('New password')
    const confirmation = view.getByLabelText('Confirm password')
    for (const field of [currentPassword, newPassword, confirmation]) {
      await userEvent.fill(field, 'unsaved')
      await expect.element(save).toBeEnabled()
      await expect.element(reset).toBeEnabled()
      await userEvent.fill(field, '')
      await expect.element(save).toBeDisabled()
      await expect.element(reset).toBeDisabled()
    }

    await userEvent.fill(currentPassword, 'synthetic-current')
    await userEvent.fill(newPassword, 'synthetic-new-password')
    await userEvent.fill(confirmation, 'synthetic-new-password')
    await userEvent.click(save)
    await vi.waitFor(() => expect(notices.error).toHaveBeenCalledWith(i18n.t('identity.wrongPassword')))
    expect(fetch.mock.calls.map(([url]) => url)).toEqual([
      '/api/admin/v1/profile/password-change',
      '/api/admin/v1/session',
    ])
    expect(useIdentitySession.getState().session?.audience).toBe('management')
    await expect.element(save).toBeEnabled()
    await expect.element(reset).toBeEnabled()
  })

  it('discards the previous owner drafts when the authenticated principal changes', async () => {
    const view = await screen()
    await userEvent.fill(view.getByLabelText('Display name'), 'Private draft')
    await userEvent.fill(
      view.getByLabelText('Current password', { exact: true }),
      'synthetic-current'
    )
    seedIdentitySession({
      ...session,
      id: 'another-session',
      user_id: 'another-user',
    })
    useIdentitySession.getState().setProfile({
      ...profile,
      id: 'another-user',
      display_name: 'Another customer',
    })
    await expect
      .element(view.getByLabelText('Display name'))
      .toHaveValue('Another customer')
    await expect
      .element(view.getByLabelText('Current password', { exact: true }))
      .toHaveValue('')
  })
})
