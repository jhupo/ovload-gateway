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
import { UserAuthForm } from './components/user-auth-form'

export function SignIn() {
  const { t } = useTranslation()
  return (
    <AuthLayout
      footer={
        <>
          {t('auth.no_account')}{' '}
          <Link
            to='/sign-up'
            className='font-medium text-blue-600 underline-offset-4 hover:underline dark:text-blue-400'
          >
            {t('auth.register_btn')}
          </Link>
        </>
      }
    >
      <Card className='auth-card gap-6 rounded-2xl py-7'>
        <CardHeader className='space-y-1 px-7 text-center'>
          <CardTitle className='text-xl font-bold tracking-tight'>
            {t('auth.welcome_title')}
          </CardTitle>
          <CardDescription className='text-xs'>
            {t('auth.welcome_subtitle')}
          </CardDescription>
        </CardHeader>
        <CardContent className='px-7'>
          <UserAuthForm />
        </CardContent>
      </Card>
    </AuthLayout>
  )
}
