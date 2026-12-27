import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { useErrorNavigation } from './error-navigation'

type GeneralErrorProps = React.HTMLAttributes<HTMLDivElement> & {
  minimal?: boolean
}

export function GeneralError({
  className,
  minimal = false,
}: GeneralErrorProps) {
  const { goBack, goHome } = useErrorNavigation()
  const { t } = useTranslation()
  return (
    <div className={cn('h-svh w-full', className)}>
      <div className='m-auto flex h-full w-full flex-col items-center justify-center gap-2'>
        {!minimal && (
          <h1 className='text-[7rem] leading-tight font-bold'>500</h1>
        )}
        <span className='font-medium'>{t('errors.server_error_title')}</span>
        <p className='text-center text-muted-foreground'>
          {t('errors.server_error_desc')}
        </p>
        {!minimal && (
          <div className='mt-6 flex gap-4'>
            <Button variant='outline' onClick={goBack}>
              {t('errors.go_back')}
            </Button>
            <Button onClick={goHome}>
              {t('errors.back_to_home')}
            </Button>
          </div>
        )}
      </div>
    </div>
  )
}
