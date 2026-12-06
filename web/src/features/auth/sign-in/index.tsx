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
    <AuthLayout>
      <Card className='auth-card shadow-sm'>
        <CardHeader className='space-y-1.5'>
          <CardTitle className='text-lg'>{t('auth.sign_in_title')}</CardTitle>
          <CardDescription className='space-y-1'>
            <span className='block'>{t('auth.sign_in_desc')}</span>
            <span className='block'>
              {t('auth.no_account')}{' '}
              <Link
                to='/sign-up'
                className='font-medium whitespace-nowrap text-foreground underline underline-offset-4 hover:text-primary'
              >
                {t('auth.sign_up_title')}
              </Link>
            </span>
          </CardDescription>
        </CardHeader>
        <CardContent>
          <UserAuthForm />
        </CardContent>
      </Card>
    </AuthLayout>
  )
}
