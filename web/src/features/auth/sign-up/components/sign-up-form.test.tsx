import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { render } from 'vitest-browser-react'
import { userEvent } from 'vitest/browser'
import { EmailVerification } from '../../email-verification'
import { SignUpForm } from './sign-up-form'

const state = vi.hoisted(() => ({
  verification: false,
  navigate: vi.fn(),
  registered: vi.fn(),
  notices: { error: vi.fn(), success: vi.fn(), dismiss: vi.fn() },
}))
// The auth form tests exercise credentials; the external challenge has its own requests.
vi.mock('@/lib/human-verification', () => ({
  consumeHumanToken: () => '',
  resetHumanVerification: vi.fn(),
}))
vi.mock('@/features/auth/human-verification', () => ({
  HumanVerification: () => null,
  consumeHumanToken: () => '',
  resetHumanVerification: vi.fn(),
}))
vi.mock('@tanstack/react-router', async (importOriginal) => ({
  ...await importOriginal<typeof import('@tanstack/react-router')>(),
  useNavigate: () => state.navigate,
}))
vi.mock('sonner', () => ({ toast: state.notices }))
vi.mock('../../use-auth-policy', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../use-auth-policy')>(),
  useAuthPolicy: () => ({
    data: {
      registration_enabled: true,
      verification_required: state.verification,
      revision: 1,
      consent: { kind: 'disabled' },
      oauth_providers: [],
    },
    isPending: false,
    isError: false,
  }),
}))

const props = {
  agreementChanged: false,
  email: '',
  invitation: '',
  onInvitationChange: vi.fn(),
  onRegistered: state.registered,
}

async function registration() {
  const view = await render(<SignUpForm {...props} />)
  await userEvent.fill(
    view.getByLabelText('Email', { exact: true }),
    'reader@example.invalid'
  )
  await userEvent.fill(
    view.getByLabelText('Password', { exact: true }),
    'example-password'
  )
  return view
}

describe('SignUpForm', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    state.verification = false
    window.history.replaceState(null, '', window.location.pathname)
  })
  afterEach(() => vi.unstubAllGlobals())

  it('validates fields before sending a registration request', async () => {
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    const view = await render(<SignUpForm {...props} />)
    await userEvent.click(
      view.getByRole('button', { name: 'Continue', exact: true })
    )
    expect(fetch).not.toHaveBeenCalled()
    await expect.element(view.getByLabelText('Email', { exact: true })).toHaveFocus()
  })

  it('rejects a short password before dispatch', async () => {
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    const view = await registration()
    await userEvent.fill(
      view.getByLabelText('Password', { exact: true }),
      'short'
    )
    await userEvent.click(
      view.getByRole('button', { name: 'Continue', exact: true })
    )
    expect(fetch).not.toHaveBeenCalled()
    await expect
      .element(view.getByLabelText('Password', { exact: true }))
      .toHaveFocus()
  })

  it('submits the backend contract and clears passwords after acceptance', async () => {
    const fetch = vi.fn().mockResolvedValue(Response.json({}, { status: 202 }))
    vi.stubGlobal('fetch', fetch)
    const view = await registration()
    await userEvent.click(
      view.getByRole('button', { name: 'Continue', exact: true })
    )
    await vi.waitFor(() =>
      expect(state.notices.success).toHaveBeenCalledWith('Request accepted')
    )
    expect(fetch).toHaveBeenCalledTimes(1)
    expect(fetch.mock.calls[0][0]).toBe('/api/v1/auth/registrations')
    expect(JSON.parse(fetch.mock.calls[0][1].body)).toEqual({
      email: 'reader@example.invalid',
      display_name: 'reader',
      password: 'example-password',
    })
    await expect
      .element(view.getByLabelText('Password', { exact: true }))
      .toHaveValue('')
    expect(state.registered).toHaveBeenCalledWith('reader@example.invalid', false)
  })

  it('uses the emailed token when verification is required', async () => {
    state.verification = true
    const fetch = vi
      .fn()
      .mockResolvedValueOnce(Response.json({}, { status: 202 }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
    vi.stubGlobal('fetch', fetch)
    const view = await registration()
    await userEvent.click(
      view.getByRole('button', { name: 'Continue', exact: true })
    )
    await vi.waitFor(() => expect(state.registered).toHaveBeenCalledWith('reader@example.invalid', true))
    await view.rerender(
      <EmailVerification
        email='reader@example.invalid'
        backLabel='Back'
        onBack={vi.fn()}
        onAgreementChanged={vi.fn()}
      />
    )
    await userEvent.fill(view.getByLabelText('Verification token'), '123456')
    await userEvent.click(
      view.getByRole('button', { name: 'Verify', exact: true })
    )
    await expect.element(view.getByLabelText('Verification token')).toHaveFocus()
    expect(fetch).toHaveBeenCalledTimes(1)
    const token = 'a'.repeat(43)
    await userEvent.fill(view.getByLabelText('Verification token'), token)
    await userEvent.click(
      view.getByRole('button', { name: 'Verify', exact: true })
    )
    await vi.waitFor(() => expect(state.navigate).toHaveBeenCalledWith({ to: '/sign-in', replace: true }))
    expect(fetch.mock.calls[1][0]).toBe('/api/v1/auth/registrations/verify')
    expect(JSON.parse(fetch.mock.calls[1][1].body)).toEqual({ token })
  })

  it('keeps registration fields available when the server rejects the request', async () => {
    vi.stubGlobal(
      'fetch',
      vi
        .fn()
        .mockResolvedValue(
          Response.json(
            { error: { code: 'identity.unavailable', message: 'Unavailable' } },
            { status: 503 }
          )
        )
    )
    const view = await registration()
    await userEvent.click(
      view.getByRole('button', { name: 'Continue', exact: true })
    )
    await vi.waitFor(() => expect(state.notices.error).toHaveBeenCalled())
    expect(state.notices.success).not.toHaveBeenCalled()
    await expect
      .element(view.getByLabelText('Password', { exact: true }))
      .toHaveValue('example-password')
  })
})
