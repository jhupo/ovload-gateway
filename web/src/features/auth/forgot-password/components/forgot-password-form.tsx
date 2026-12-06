import { useState, type FormEvent } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { KeyRound, Loader2, Mail, ShieldCheck } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { apiRequest } from '@/api/client'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { RequestErrorToast } from '@/components/request-error-toast'
import { FloatingLabelField } from '@/components/shadcn-space/label/label-06'
import { HumanVerification } from '@/features/auth/human-verification'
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
      className={cn('auth-step grid gap-6', className)}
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
        <FloatingLabelField
          id='recovery-email'
          name='email'
          label={t('auth.email')}
          icon={Mail}
          type='email'
          autoComplete='email'
          disabled={recoveryDisabled}
          required
        />
      ) : (
        <>
          <FloatingLabelField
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
          <FloatingLabelField
            id='recovery-password'
            name='new_password'
            label={t('identity.newPassword')}
            icon={KeyRound}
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
        className='auth-submit mt-2 h-11 w-full'
        disabled={pending || !policy.data?.recovery_enabled}
      >
        {pending && <Loader2 className='size-4 animate-spin' aria-hidden='true' />}
        {t('identity.resetPasswordConfirm')}
      </Button>
    </form>
  )
}
