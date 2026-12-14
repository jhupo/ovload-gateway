import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { render } from 'vitest-browser-react'
import { userEvent } from 'vitest/browser'
import { useAuthPolicy } from '../../use-auth-policy'
import { ForgotPasswordForm } from './forgot-password-form'

const notices = vi.hoisted(() => ({ error: vi.fn(), dismiss: vi.fn() }))
vi.mock('sonner', () => ({ toast: notices }))
const state = vi.hoisted(() => ({
  sent: vi.fn(),
  complete: vi.fn(),
}))
vi.mock('@/features/auth/human-verification', () => ({
  HumanVerification: () => null,
}))
vi.mock('@tanstack/react-router', () => ({ Link: () => null }))
vi.mock('../../use-auth-policy', () => ({
  useAuthPolicy: () => ({
    data: { recovery_enabled: true, consent: { kind: 'disabled' } },
    isPending: false,
    isError: false,
  }),
}))

function TestForm({ step }: { step: 'request' | 'confirm' }) {
  const policy = useAuthPolicy()
  return (
    <ForgotPasswordForm
      step={step}
      policy={policy}
      email=''
      seconds={0}
      onSent={state.sent}
      onComplete={state.complete}
    />
  )
}

describe('ForgotPasswordForm', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('blocks an empty email without sending a request', async () => {
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    const view = await render(<TestForm step='request' />)
    await userEvent.click(
      view.getByRole('button', { name: 'Send reset link', exact: true })
    )
    await expect
      .element(view.getByLabelText('Email', { exact: true }))
      .toBeInvalid()
    expect(fetch).not.toHaveBeenCalled()
    expect(state.complete).not.toHaveBeenCalled()
  })

  it('requests an email and confirms the token before returning to sign in', async () => {
    const fetch = vi
      .fn()
      .mockResolvedValueOnce(Response.json({}, { status: 202 }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
    vi.stubGlobal('fetch', fetch)
    const view = await render(<TestForm step='request' />)
    await userEvent.fill(
      view.getByLabelText('Email', { exact: true }),
      'reader@example.invalid'
    )
    await userEvent.click(
      view.getByRole('button', { name: 'Send reset link', exact: true })
    )
    await vi.waitFor(() => expect(state.sent).toHaveBeenCalledWith('reader@example.invalid'))
    await view.rerender(<TestForm step='confirm' />)
    expect(fetch.mock.calls[0][0]).toBe('/api/v1/auth/password-reset')
    expect(JSON.parse(fetch.mock.calls[0][1].body)).toEqual({
      email: 'reader@example.invalid',
    })
    expect(state.complete).not.toHaveBeenCalled()
    const token = 'a'.repeat(43)
    await userEvent.fill(view.getByLabelText('Verification token'), token)
    await userEvent.fill(
      view.getByLabelText('New password', { exact: true }),
      'replacement-password'
    )
    await userEvent.click(
      view.getByRole('button', { name: 'Reset password', exact: true })
    )
    await vi.waitFor(() =>
      expect(state.complete).toHaveBeenCalledOnce()
    )
    expect(fetch.mock.calls[1][0]).toBe('/api/v1/auth/password-reset/confirm')
    expect(JSON.parse(fetch.mock.calls[1][1].body)).toEqual({
      token,
      new_password: 'replacement-password',
    })
  })

  it('preserves the email when the request fails', async () => {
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
    const view = await render(<TestForm step='request' />)
    await userEvent.fill(
      view.getByLabelText('Email', { exact: true }),
      'reader@example.invalid'
    )
    await userEvent.click(
      view.getByRole('button', { name: 'Send reset link', exact: true })
    )
    await vi.waitFor(() => expect(notices.error).toHaveBeenCalled())
    expect(state.sent).not.toHaveBeenCalled()
    await expect
      .element(view.getByLabelText('Email', { exact: true }))
      .toHaveValue('reader@example.invalid')
    expect(state.complete).not.toHaveBeenCalled()
  })

  it('opens email links at confirmation and rejects malformed or expired tokens', async () => {
    const fetch = vi
      .fn()
      .mockResolvedValue(
        Response.json(
          { error: { code: 'identity.invalid', message: 'Expired token' } },
          { status: 400 }
        )
      )
    vi.stubGlobal('fetch', fetch)
    const view = await render(<TestForm step='confirm' />)
    await userEvent.fill(view.getByLabelText('Verification token'), '123456')
    await userEvent.fill(
      view.getByLabelText('New password', { exact: true }),
      'replacement-password'
    )
    await userEvent.click(
      view.getByRole('button', { name: 'Reset password', exact: true })
    )
    await expect
      .element(view.getByLabelText('Verification token'))
      .toBeInvalid()
    expect(fetch).not.toHaveBeenCalled()
    notices.error.mockClear()
    await userEvent.fill(
      view.getByLabelText('Verification token'),
      'a'.repeat(43)
    )
    await userEvent.click(
      view.getByRole('button', { name: 'Reset password', exact: true })
    )
    await vi.waitFor(() => expect(notices.error).toHaveBeenCalled())
    expect(state.complete).not.toHaveBeenCalled()
    expect(state.sent).not.toHaveBeenCalled()
  })
})
