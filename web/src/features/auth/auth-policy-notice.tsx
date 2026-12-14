import { RequestErrorToast } from '@/components/request-error-toast'
import { useTranslation } from 'react-i18next'
import { Skeleton } from '@/components/ui/skeleton'
import type { useAuthPolicy } from './use-auth-policy'

export function AuthPolicyNotice({
  policy,
  purpose = 'sign-in',
}: {
  policy: ReturnType<typeof useAuthPolicy>
  purpose?: 'sign-in' | 'sign-up' | 'recovery'
}) {
  const { t } = useTranslation()
  if (!policy.data && !policy.isError && purpose !== 'recovery') {
    return <ConsentSkeleton />
  }
  if (policy.isError) {
    const message = {
      'sign-in': t('auth.policy_unavailable'),
      'sign-up': t('auth.registration_unavailable'),
      recovery: t('auth.recovery_unavailable'),
    }
    return (
      <RequestErrorToast
        message={message[purpose]}
        retry={policy.refetch}
        retryLabel={purpose === 'sign-in' ? t('auth.policy_reload') : t('identity.retry')}
        busy={policy.isFetching}
      />
    )
  }
  if (purpose !== 'recovery' && policy.data?.consent.kind === 'pending_publication') {
    return <RequestErrorToast warning message={t('authConsent.pending')} />
  }
  return null
}

export function ConsentSkeleton() {
  const { t } = useTranslation()
  return (
    <div role='status' aria-label={t('common.loading')}>
      <div className='flex h-11 items-center gap-2'>
        <Skeleton className='size-5' />
        <Skeleton className='h-4 w-4/5' />
      </div>
      <div className='auth-documents ps-7'>
        {[0, 1, 2, 3].map(index => (
          <div key={index} className='grid items-center'>
            <Skeleton className='h-4 w-4/5' />
          </div>
        ))}
      </div>
    </div>
  )
}
