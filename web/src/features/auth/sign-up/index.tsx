import { useState } from 'react'
import { useLocation, useNavigate, useSearch } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { AuthLayout } from '../auth-layout'
import { EmailVerification } from '../email-verification'
import { SignUpForm } from './components/sign-up-form'
import { useAuthPolicy } from '../use-auth-policy'

export function SignUp() {
  const { agreementChanged } = useSearch({ from: '/(auth)/sign-up' })
  const { t } = useTranslation()
  const navigate = useNavigate({ from: '/sign-up' })
  const verifying = useLocation({ select: location => location.hash === 'verify-email' })
  const referral = useLocation({ select: location => new URLSearchParams(location.searchStr).get('ref') ?? '' })
  const policy = useAuthPolicy()
  const [email, setEmail] = useState('')
  const [invitation, setInvitation] = useState(referral)

  function backToRegistration(changed: boolean) {
    if (changed) void policy.refetch()
    void navigate({
      to: '/sign-up',
      search: previous => ({ ...previous, agreementChanged: changed || undefined }),
      hash: '',
      replace: true,
    })
  }

  if (verifying) {
    return (
      <AuthLayout title={t('auth.verify_email')} description={t('auth.verify_instructions')}>
        <EmailVerification
          email={email}
          backLabel={t('auth.back_to_registration')}
          onBack={() => backToRegistration(false)}
          onAgreementChanged={() => backToRegistration(true)}
        />
      </AuthLayout>
    )
  }

  return (
    <AuthLayout
      compact
      title={t('auth.sign_up_title')}
      description={t('auth.sign_up_desc')}
      footer={{ text: t('auth.have_account'), to: '/sign-in', label: t('auth.sign_in_btn') }}
    >
      <SignUpForm
        agreementChanged={agreementChanged === true}
        email={email}
        invitation={invitation}
        onInvitationChange={setInvitation}
        onRegistered={(address, needsVerification) => {
          if (!needsVerification) return navigate({ to: '/sign-in', replace: true })
          setEmail(address)
          return navigate({ to: '/sign-up', search: true, hash: 'verify-email' })
        }}
      />
    </AuthLayout>
  )
}
