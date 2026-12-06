import { Link } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { AuthLayout } from '../auth-layout'
import { ForgotPasswordForm } from './components/forgot-password-form'

export function ForgotPassword() {
  const { t } = useTranslation()
  return (
    <AuthLayout>
      <Card className='auth-card shadow-sm'>
        <CardHeader className='space-y-1.5'>
          <CardTitle className='text-lg'>
            {t('identity.resetPasswordConfirm')}
          </CardTitle>
          <CardDescription>
            <Link
              to='/sign-in'
              className='font-medium whitespace-nowrap text-foreground underline underline-offset-4 hover:text-primary'
            >
              {t('auth.sign_in_title')}
            </Link>
          </CardDescription>
        </CardHeader>
        <CardContent>
          <ForgotPasswordForm />
        </CardContent>
      </Card>
    </AuthLayout>
  )
}
