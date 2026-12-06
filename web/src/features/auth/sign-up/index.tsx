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
import { SignUpForm } from './components/sign-up-form'

export function SignUp() {
  const { t } = useTranslation()
  return (
    <AuthLayout>
      <Card className='auth-card shadow-sm'>
        <CardHeader className='space-y-1.5'>
          <CardTitle className='text-lg'>{t('auth.sign_up_title')}</CardTitle>
          <CardDescription>
            {t('auth.have_account')}{' '}
            <Link
              to='/sign-in'
              className='font-medium whitespace-nowrap text-foreground underline underline-offset-4 hover:text-primary'
            >
              {t('auth.sign_in_title')}
            </Link>
          </CardDescription>
        </CardHeader>
        <CardContent>
          <SignUpForm />
        </CardContent>
      </Card>
    </AuthLayout>
  )
}
