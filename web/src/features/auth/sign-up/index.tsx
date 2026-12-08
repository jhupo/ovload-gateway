import { Link } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { useSiteIdentity } from '@/hooks/use-site-identity'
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
  const identity = useSiteIdentity()
  const brand =
    identity.data?.name ||
    (typeof document !== 'undefined' && document.title) ||
    'Ovload Gateway'

  return (
    <AuthLayout
      footer={
        <>
          {t('auth.have_account')}{' '}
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
            {t('auth.sign_up_title')}
          </CardTitle>
          <CardDescription className='text-xs'>
            {t('auth.sign_up_subtitle', { brand })}
          </CardDescription>
        </CardHeader>
        <CardContent className='px-7'>
          <SignUpForm />
        </CardContent>
      </Card>
    </AuthLayout>
  )
}
