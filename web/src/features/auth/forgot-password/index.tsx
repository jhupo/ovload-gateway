import { useState } from 'react'
import { Link, useLocation, useNavigate } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { AuthLayout } from '../auth-layout'
import { verificationToken } from '../auth-validation'
import { useAuthPolicy } from '../use-auth-policy'
import { useResendCooldown } from '../use-resend-cooldown'
import { ForgotPasswordForm } from './components/forgot-password-form'

export function ForgotPassword() {
  const { t } = useTranslation()
  const navigate = useNavigate({ from: '/forgot-password' })
  const hash = useLocation({ select: location => location.hash })
  const [email, setEmail] = useState('')
  const policy = useAuthPolicy()
  const cooldown = useResendCooldown()
  const [step] = hash.split('&')
  const sent = step === 'sent'
  const confirming = step === 'confirm'
  const token = confirming
    ? verificationToken.safeParse(new URLSearchParams(hash).get('token')).data
    : undefined

  if (step === 'complete') {
    return (
      <AuthLayout title={t('auth.reset_complete')} description={t('identity.passwordChanged')}>
        <Button asChild className='h-11 w-full'>
          <Link to='/sign-in' replace>{t('auth.sign_in_btn')}</Link>
        </Button>
      </AuthLayout>
    )
  }

  const disabled = policy.data?.recovery_enabled === false && !policy.isError
  const title = sent ? t('auth.check_inbox') : confirming ? t('identity.newPassword') : t('auth.reset_password_title')
  const description = sent
    ? t('identity.passwordResetSent')
    : confirming
      ? token ? t('identity.passwordLength') : t('auth.reset_instructions')
      : t('auth.reset_password_subtitle')

  return (
    <AuthLayout
      title={title}
      description={disabled ? undefined : description}
      footer={{ text: t('auth.remember_password'), to: '/sign-in', label: t('auth.sign_in_btn') }}
    >
      <ForgotPasswordForm
        key={hash}
        policy={policy}
        step={confirming ? 'confirm' : sent ? 'sent' : 'request'}
        token={token}
        email={email}
        seconds={cooldown.seconds}
        onSent={async address => {
          setEmail(address)
          cooldown.start()
          if (!sent) await navigate({ hash: 'sent' })
        }}
        onComplete={() => navigate({ hash: 'complete', replace: true })}
      />
    </AuthLayout>
  )
}
