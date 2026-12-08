import { useState } from 'react'
import { useForm } from 'react-hook-form'
import { useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { Loader2, Lock, LogIn, Mail } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { apiRequest } from '@/api/client'
import { ApiError } from '@/api/errors'
import type { IdentitySession } from '@/api/types'
import { useIdentitySession } from '@/stores/identity-session'
import { managementHomePath } from '@/lib/route-authority'
import { Button } from '@/components/ui/button'
import { HumanVerification } from '@/features/auth/human-verification'
import { AuthField } from '../../auth-field'
import '../../auth.css'
import { Consent } from '../../consent'
import { OAuthButtons } from '../../oauth-buttons'
import { useAuthPolicy } from '../../use-auth-policy'

type Credentials = { login: string; password: string }

export function UserAuthForm() {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const policy = useAuthPolicy()
  const [consent, setConsent] = useState<number | null>(null)
  const [isSubmitting, setIsSubmitting] = useState(false)
  const [fieldErrors, setFieldErrors] = useState<{
    login?: string
    password?: string
  }>({})
  const { register } = useForm<Credentials>({
    defaultValues: { login: '', password: '' },
  })
  const loginField = register('login', {
    onChange: () =>
      setFieldErrors((prev) =>
        prev.login ? { ...prev, login: undefined } : prev
      ),
  })
  const passwordField = register('password', {
    onChange: () =>
      setFieldErrors((prev) =>
        prev.password ? { ...prev, password: undefined } : prev
      ),
  })
  function submitForm(form: HTMLFormElement) {
    const values = new FormData(form)
    const login = String(values.get('login') ?? '').trim()
    const password = String(values.get('password') ?? '')
    const loginError = !login ? t('identity.usernameRequired') : undefined
    const passwordError = !password
      ? t('validation.password_required')
      : password.length > 256
        ? t('validation.password_too_long')
        : undefined
    const errors = [loginError, passwordError].filter(Boolean) as string[]
    if (errors.length > 0) {
      setFieldErrors({ login: loginError, password: passwordError })
      const invalid = form.elements.namedItem(!login ? 'login' : 'password')
      if (invalid instanceof HTMLInputElement) invalid.focus()
      toast.error(errors.join(' · '), { id: 'sign-in-error' })
      return
    }
    setFieldErrors({})
    void onSubmit({ login, password })
  }
  async function onSubmit(data: Credentials) {
    const login = data.login.trim()
    setIsSubmitting(true)
    let owner = useIdentitySession.getState().session?.id
    let authenticated = false
    try {
      const { data: session } = await apiRequest<IdentitySession>(
        'customer',
        '/auth/sessions',
        {
          method: 'POST',
          public: true,
          body: {
            login,
            password: data.password,
            consent_revision: policy.data?.supports_consent
              ? consent
              : undefined,
          },
        }
      )
      authenticated = true
      if (useIdentitySession.getState().session?.id !== owner) return
      queryClient.clear()
      useIdentitySession.getState().setSession(session)
      owner = session.id
      await Promise.all([
        useIdentitySession.getState().refreshProfile(),
        session.audience === 'management'
          ? useIdentitySession.getState().refreshPermissions()
          : Promise.resolve(),
      ])
      if (useIdentitySession.getState().session?.id !== session.id) return
      await navigate({
        to:
          session.audience === 'customer'
            ? '/user/dashboard'
            : managementHomePath(),
        replace: true,
      })
    } catch (error) {
      if (useIdentitySession.getState().session?.id !== owner) return
      if (authenticated) useIdentitySession.getState().clear()
      const message =
        !authenticated &&
        error instanceof ApiError &&
        error.status === 401 &&
        error.code === 'identity.unauthorized'
          ? t('auth.invalid_credentials')
          : authenticated
            ? t('auth.session_init_failed')
            : error instanceof Error
              ? error.message
              : t('auth.error')
      const diagnostic =
        error instanceof ApiError && error.requestId
          ? `${message} (${error.status}, ${t('auth.request_id')}: ${error.requestId})`
          : error instanceof ApiError
            ? `${message} (${error.status})`
            : message
      toast.error(diagnostic, { id: 'sign-in-error' })
    } finally {
      setIsSubmitting(false)
    }
  }
  return (
    <form
      noValidate
      onSubmit={(event) => {
        event.preventDefault()
        submitForm(event.currentTarget)
      }}
      className='auth-step grid gap-4'
    >
      <AuthField
        label={t('auth.email')}
        icon={Mail}
        type='text'
        placeholder={t('auth.email_placeholder')}
        autoComplete='username'
        error={fieldErrors.login}
        {...loginField}
      />
      <div className='space-y-1.5'>
        <AuthField
          label={t('auth.password')}
          icon={Lock}
          type='password'
          placeholder={t('auth.password_placeholder')}
          autoComplete='current-password'
          error={fieldErrors.password}
          {...passwordField}
        />
        <div className='flex justify-end'>
          <Link
            to='/forgot-password'
            className='text-xs font-medium text-blue-600 underline-offset-4 hover:underline dark:text-blue-400'
          >
            {t('auth.forgot_password_link')}
          </Link>
        </div>
      </div>
      <HumanVerification />
      <Button
        type='submit'
        className='h-10 w-full rounded-lg bg-blue-600 text-sm font-medium text-white shadow-xs hover:bg-blue-700 dark:bg-blue-600 dark:hover:bg-blue-500'
        disabled={
          isSubmitting ||
          Boolean(
            policy.data?.agreement?.enabled && consent !== policy.data.revision
          )
        }
      >
        {isSubmitting ? (
          <Loader2 className='size-4 animate-spin' aria-hidden='true' />
        ) : (
          <LogIn className='size-4' aria-hidden='true' />
        )}
        {t('auth.sign_in_btn')}
      </Button>
      <Consent revision={consent} onChange={setConsent} />
      <OAuthButtons consent={consent} />
    </form>
  )
}
