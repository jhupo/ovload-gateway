import { RequestErrorToast } from '@/components/request-error-toast'
import { useState } from 'react'
import { Link } from '@tanstack/react-router'
import { zodResolver } from '@hookform/resolvers/zod'
import { useForm } from 'react-hook-form'
import { z } from 'zod'
import { Loader2, Lock, Mail, ShieldCheck } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { apiRequest } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import { AuthField } from '../../auth-field'
import { AuthPolicyNotice } from '../../auth-policy-notice'
import { emailAddress, newPassword, verificationToken } from '../../auth-validation'
import { HumanVerification } from '../../human-verification'
import type { useAuthPolicy } from '../../use-auth-policy'

const requestSchema = z.object({ email: emailAddress })
const confirmSchema = z.object({ token: verificationToken, new_password: newPassword })

export function ForgotPasswordForm({
  step,
  policy,
  token,
  email,
  seconds,
  onSent,
  onComplete,
}: {
  step: 'request' | 'sent' | 'confirm'
  policy: ReturnType<typeof useAuthPolicy>
  token?: string
  email: string
  seconds: number
  onSent: (address: string) => Promise<void>
  onComplete: () => Promise<void>
}) {
  const { t } = useTranslation()
  const [error, setError] = useState<string>()
  const confirming = step === 'confirm'
  const sent = step === 'sent'
  const needsEmail = step === 'request' || (sent && !email)
  const request = useForm({ resolver: zodResolver(requestSchema), defaultValues: { email } })
  const reset = useForm({
    resolver: zodResolver(confirmSchema),
    defaultValues: { token: token ?? '', new_password: '' },
  })
  const emailError = request.formState.errors.email?.message
  const tokenError = reset.formState.errors.token?.message
  const passwordError = reset.formState.errors.new_password?.message
  const validation = confirming ? tokenError ?? passwordError : emailError
  const pending = request.formState.isSubmitting || reset.formState.isSubmitting
  const blocked = pending || !policy.data?.recovery_enabled || policy.isError || (sent && seconds > 0)

  async function submit(body: z.infer<typeof requestSchema> | z.infer<typeof confirmSchema>) {
    if (blocked) return
    setError(undefined)
    try {
      const path = 'email' in body ? '/auth/password-reset' : '/auth/password-reset/confirm'
      await apiRequest('customer', path, { method: 'POST', public: true, body })
      if ('email' in body) await onSent(body.email)
      else await onComplete()
    } catch (error) {
      setError(error instanceof Error ? error.message : t('auth.error'))
    }
  }

  if (policy.data?.recovery_enabled === false && !policy.isError) {
    return <p role='status' className='text-sm text-muted-foreground'>{t('identity.recoveryDisabled')}</p>
  }
  const Icon = pending ? Loader2 : confirming ? Lock : Mail
  return (
    <form
      noValidate
      className='auth-step grid gap-4'
      onSubmit={confirming ? reset.handleSubmit(submit) : request.handleSubmit(submit)}
    >
      {needsEmail && (
        <AuthField
          id='recovery-email'
          label={t('auth.email')}
          placeholder={t('auth.email_placeholder')}
          icon={Mail}
          type='email'
          autoComplete='email'
          error={emailError && t(emailError)}
          {...request.register('email')}
        />
      )}
      {sent && email && <p role='status' className='text-center text-sm break-all'>{email}</p>}
      {confirming && (
        <>
          {!token && (
            <AuthField
              id='recovery-token'
              label={t('identity.token')}
              icon={ShieldCheck}
              autoComplete='off'
              autoCapitalize='none'
              spellCheck={false}
              error={tokenError && t(tokenError)}
              {...reset.register('token')}
            />
          )}
          <AuthField
            id='recovery-password'
            label={t('identity.newPassword')}
            hint={token ? undefined : t('auth.password_min_hint')}
            icon={Lock}
            type='password'
            autoComplete='new-password'
            error={passwordError && t(passwordError)}
            {...reset.register('new_password')}
          />
        </>
      )}
      <HumanVerification />
      <AuthPolicyNotice policy={policy} purpose='recovery' />
      <RequestErrorToast
        message={validation ? t(validation) : error}
        attempt={confirming ? reset.formState.submitCount : request.formState.submitCount}
      />
      {sent && (
        <Button asChild className='h-11'>
          <Link to='/forgot-password' hash='confirm'>{t('auth.enter_token')}</Link>
        </Button>
      )}
      {policy.isPending ? (
        <Skeleton role='status' aria-label={t('common.loading')} className='h-11 w-full' />
      ) : (
        <Button type='submit' className='h-11 w-full' variant={sent ? 'outline' : 'default'} disabled={blocked}>
          <Icon className={pending ? 'animate-spin' : undefined} aria-hidden='true' />
          {confirming ? t('identity.resetPasswordConfirm') : sent ? t('auth.resend_reset') : t('auth.send_reset_link')}
          {sent && seconds > 0 && ` (${seconds}s)`}
        </Button>
      )}
      {!needsEmail && (
        <Button asChild variant='ghost' className='h-11'>
          <Link to='/forgot-password' hash='' replace>
            {sent ? t('auth.change_email') : t('auth.request_again')}
          </Link>
        </Button>
      )}
    </form>
  )
}
