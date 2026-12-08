import { useState, type FormEvent } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { Loader2, Lock, Mail, ShieldCheck } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { apiRequest } from '@/api/client'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { RequestErrorToast } from '@/components/request-error-toast'
import { HumanVerification } from '@/features/auth/human-verification'
import { AuthField } from '../../auth-field'
import '../../auth.css'
import { useAuthPolicy } from '../../use-auth-policy'

export function ForgotPasswordForm({
  className,
  ...props
}: React.HTMLAttributes<HTMLFormElement>) {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const [confirming, setConfirming] = useState(() =>
    window.location.hash.startsWith('#confirm')
  )
  const [pending, setPending] = useState(false)
  const policy = useAuthPolicy()
  const recoveryDisabled = Boolean(
    policy.data && !policy.data.recovery_enabled
  )
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    if (!form.reportValidity()) return
    const values = new FormData(form)
    setPending(true)
    try {
      await apiRequest(
        'customer',
        confirming ? '/auth/password-reset/confirm' : '/auth/password-reset',
        {
          method: 'POST',
          public: true,
          body: confirming
            ? {
                token: values.get('token'),
                new_password: values.get('new_password'),
              }
            : { email: values.get('email') },
        }
      )
      form.reset()
      if (confirming) {
        toast.success(t('identity.passwordChanged'))
        await navigate({ to: '/sign-in' })
      } else {
        toast.success(t('identity.passwordResetSent'))
        setConfirming(true)
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setPending(false)
    }
  }
  return (
    <form
      onSubmit={submit}
      className={cn('auth-step grid gap-4', className)}
      {...props}
    >
      {policy.isError ? (
        <RequestErrorToast
          message={policy.error.message}
          retry={() => void policy.refetch()}
        />
      ) : recoveryDisabled ? (
        <div
          role='status'
          className='rounded-lg border border-border bg-muted/50 px-3 py-2 text-xs text-muted-foreground'
        >
          {t('identity.recoveryDisabled')}
        </div>
      ) : null}
      {!confirming ? (
        <AuthField
          id='recovery-email'
          name='email'
          label={t('auth.email')}
          placeholder={t('auth.email_placeholder')}
          icon={Mail}
          type='email'
          autoComplete='email'
          disabled={recoveryDisabled}
          required
        />
      ) : (
        <>
          <AuthField
            id='recovery-token'
            name='token'
            label={t('identity.token')}
            icon={ShieldCheck}
            type='text'
            defaultValue={
              new URLSearchParams(
                window.location.hash.split('&').slice(1).join('&')
              ).get('token') ?? ''
            }
            disabled={recoveryDisabled}
            required
            pattern='[A-Za-z0-9_\-]{43}'
            autoComplete='off'
          />
          <AuthField
            id='recovery-password'
            name='new_password'
            label={t('identity.newPassword')}
            placeholder={t('auth.create_password_placeholder')}
            hint={t('auth.password_min_hint')}
            icon={Lock}
            type='password'
            disabled={recoveryDisabled}
            required
            minLength={12}
            maxLength={256}
            autoComplete='new-password'
          />
        </>
      )}
      <HumanVerification />
      <Button
        type='submit'
        className='h-10 w-full rounded-lg bg-blue-600 text-sm font-medium text-white shadow-xs hover:bg-blue-700 dark:bg-blue-600 dark:hover:bg-blue-500'
        disabled={pending || !policy.data?.recovery_enabled}
      >
        {pending ? (
          <Loader2 className='size-4 animate-spin' aria-hidden='true' />
        ) : (
          <Mail className='size-4' aria-hidden='true' />
        )}
        {confirming
          ? t('identity.resetPasswordConfirm')
          : t('auth.send_reset_link')}
      </Button>
    </form>
  )
}
