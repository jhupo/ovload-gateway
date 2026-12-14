import { useNavigate } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { AuthLayout } from '../auth-layout'
import { EmailVerification } from '../email-verification'

export function Otp() {
  const { t } = useTranslation()
  const navigate = useNavigate()
  return (
    <AuthLayout title={t('auth.verify_email')} description={t('auth.verify_instructions')}>
      <EmailVerification
        backLabel={t('auth.sign_in_btn')}
        onBack={() => void navigate({ to: '/sign-in' })}
        onAgreementChanged={() => void navigate({ to: '/sign-up', search: { agreementChanged: true } })}
      />
    </AuthLayout>
  )
}
