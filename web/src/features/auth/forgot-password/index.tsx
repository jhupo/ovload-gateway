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
    <AuthLayout
      footer={
        <>
          {t('auth.remember_password')}{' '}
          <Link
            to='/sign-in'
            className='font-medium text-blue-600 underline-offset-4 hover:underline dark:text-blue-400'
          >
            {t('auth.sign_in_btn')}
          </Link>
        </>
      }
    >
      <Card className='auth-card gap-6 rounded-2xl py-7'>
        <CardHeader className='space-y-1 px-7 text-center'>
          <CardTitle className='text-xl font-bold tracking-tight'>
            {t('auth.reset_password_title')}
          </CardTitle>
          <CardDescription className='text-xs'>
            {t('auth.reset_password_subtitle')}
          </CardDescription>
        </CardHeader>
        <CardContent className='px-7'>
          <ForgotPasswordForm />
        </CardContent>
      </Card>
    </AuthLayout>
  )
}
