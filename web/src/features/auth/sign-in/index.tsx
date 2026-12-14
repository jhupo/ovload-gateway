import { useSearch } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { Skeleton } from '@/components/ui/skeleton'
import { AuthLayout } from '../auth-layout'
import { ConsentSkeleton } from '../auth-policy-notice'
import { UserAuthForm } from './components/user-auth-form'

export function PendingSignIn() {
  const { t } = useTranslation()
  return (
    <AuthLayout compact title={t('auth.welcome_title')} description={t('auth.welcome_subtitle')}>
      <div aria-busy='true' className='grid gap-2.5 sm:gap-4'>
        {['login', 'password'].map(field => (
          <div key={field} className='grid gap-1.5'>
            <div className='flex items-center justify-between'>
              <Skeleton className='h-4 w-28' />
              {field === 'password' && <Skeleton className='h-4 w-24 max-sm:my-1.5' />}
            </div>
            <Skeleton className='h-11 rounded-lg' />
          </div>
        ))}
        <ConsentSkeleton />
        <Skeleton className='h-11' />
      </div>
    </AuthLayout>
  )
}

export function SignIn() {
  const { returnTo, agreementChanged } = useSearch({ from: '/(auth)/sign-in' })
  const { t } = useTranslation()
  return (
    <AuthLayout
      compact
      title={t('auth.welcome_title')}
      description={t('auth.welcome_subtitle')}
      footer={{ text: t('auth.no_account'), to: '/sign-up', label: t('auth.register_btn') }}
    >
      <UserAuthForm returnTo={returnTo} agreementChanged={agreementChanged} />
    </AuthLayout>
  )
}
