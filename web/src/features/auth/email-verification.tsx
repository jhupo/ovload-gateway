import { RequestErrorToast } from '@/components/request-error-toast'
import { useState } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { zodResolver } from '@hookform/resolvers/zod'
import { useForm } from 'react-hook-form'
import { z } from 'zod'
import { ArrowLeft, Check, Mail, ShieldCheck } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { apiRequest } from '@/api/client'
import { Button } from '@/components/ui/button'
import { AuthField } from './auth-field'
import { emailAddress, verificationToken } from './auth-validation'
import { HumanVerification } from './human-verification'
import { isAgreementChanged } from './use-auth-policy'
import { useResendCooldown } from './use-resend-cooldown'

export function EmailVerification({
  email,
  backLabel,
  onBack,
  onAgreementChanged,
}: {
  email?: string
  backLabel: string
  onBack: () => void
  onAgreementChanged: () => void
}) {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const verification = useForm({
    resolver: zodResolver(z.object({ token: verificationToken })),
    defaultValues: { token: '' },
  })
  const resend = useForm({
    resolver: zodResolver(z.object({ email: emailAddress })),
    defaultValues: { email: email ?? '' },
  })
  const { seconds, start } = useResendCooldown()
  const [sent, setSent] = useState(false)
  const [error, setError] = useState<string>()
  const pending = verification.formState.isSubmitting || resend.formState.isSubmitting
  const tokenError = verification.formState.errors.token?.message
  const emailError = resend.formState.errors.email?.message
  const attempts = verification.formState.submitCount + resend.formState.submitCount
  const validation = tokenError ?? emailError

  const sendEmail = resend.handleSubmit(async data => {
    if (pending || seconds) return
    setSent(false)
    try {
      await apiRequest('customer', '/auth/email-verification-requests', {
        method: 'POST', public: true, body: data,
      })
      setSent(true)
      start()
    } catch (error) {
      if (isAgreementChanged(error)) return onAgreementChanged()
      setError(error instanceof Error ? error.message : t('auth.error'))
    }
  })
  const verify = verification.handleSubmit(async data => {
    if (pending) return
    try {
      await apiRequest('customer', '/auth/registrations/verify', {
        method: 'POST', public: true, body: data,
      })
      verification.reset()
      toast.success(t('identity.emailVerified'))
      await navigate({ to: '/sign-in', replace: true })
    } catch (error) {
      if (isAgreementChanged(error)) return onAgreementChanged()
      setError(error instanceof Error ? error.message : t('auth.error'))
    }
  })

  return (
    <div className='auth-step grid gap-4'>
      {email && <p className='text-sm break-all text-muted-foreground'>{email}</p>}
      <form
        noValidate
        onSubmit={(event) => {
          resend.clearErrors()
          setError(undefined)
          void verify(event)
        }}
        className='grid gap-3'
      >
        <AuthField
          id='registration-token'
          label={t('identity.token')}
          icon={ShieldCheck}
          autoComplete='off'
          autoCapitalize='none'
          spellCheck={false}
          error={tokenError && t(tokenError)}
          {...verification.register('token')}
        />
        <Button type='submit' className='h-11' disabled={pending}>
          <Check aria-hidden='true' />
          {t('identity.verify')}
        </Button>
      </form>
      <RequestErrorToast message={validation ? t(validation) : error} attempt={attempts} />
      <form
        noValidate
        onSubmit={(event) => {
          verification.clearErrors()
          setError(undefined)
          void sendEmail(event)
        }}
        className='grid gap-3'
      >
        {!email && (
          <AuthField
            id='resend-email'
            label={t('identity.email')}
            icon={Mail}
            type='email'
            autoComplete='email'
            error={emailError && t(emailError)}
            {...resend.register('email')}
          />
        )}
        <HumanVerification />
        <Button type='submit' variant='outline' className='min-h-11' disabled={pending || seconds > 0}>
          {t('customerAccess.resend')}{seconds > 0 && ` (${seconds}s)`}
        </Button>
        {sent && <p role='status' className='text-sm'>{t('customerAccess.accepted')}</p>}
      </form>
      <Button type='button' variant='ghost' className='min-h-11' onClick={onBack} disabled={pending}>
        <ArrowLeft aria-hidden='true' />
        {backLabel}
      </Button>
    </div>
  )
}
