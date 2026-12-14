import { RequestErrorToast } from '@/components/request-error-toast'
import { useTranslation } from 'react-i18next'
import { Skeleton } from '@/components/ui/skeleton'
import { ApiError } from '@/api/errors'

export function QueryState({
  error,
  retry,
  busy = false,
  variant = 'list',
}: {
  error?: unknown
  retry?: () => unknown
  busy?: boolean
  variant?: 'list' | 'form'
}) {
  const { t } = useTranslation()
  if (error) return (
    <RequestErrorToast
      message={error instanceof ApiError && error.message ? error.message : t('errors.something_went_wrong')}
      retry={retry}
      busy={busy}
    />
  )
  if (variant === 'form') return (
    <div role='status' aria-label={t('common.loading')} className='@container w-full min-w-0 space-y-5'>
      <Skeleton className='h-6 w-32' />
      <div className='rounded-xl border bg-card'>
        <div className='border-b px-5 py-4'>
          <Skeleton className='h-5 w-24' />
        </div>
        <div className='grid gap-4 p-4 sm:p-5 @lg:grid-cols-2'>
          {[0, 1, 2, 3].map((field) => (
            <div key={field} className='space-y-2'>
              <Skeleton className='h-4 w-20' />
              <Skeleton className='h-9 w-full' />
            </div>
          ))}
        </div>
      </div>
    </div>
  )
  return (
    <div role='status' className='w-full min-w-0 divide-y'>
      <span className='sr-only'>{t('common.loading')}</span>
      {[0, 1, 2].map((row) => (
        <div key={row} aria-hidden='true' className='flex items-center gap-4 px-4 py-4'>
          <div className='min-w-0 flex-1 space-y-2'>
            <Skeleton className='h-4 w-2/5 max-w-48' />
            <Skeleton className='h-3 w-3/4 max-w-80' />
          </div>
          <Skeleton className='h-5 w-14 rounded-full' />
        </div>
      ))}
    </div>
  )
}
