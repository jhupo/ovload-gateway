import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { homePathForSession } from './error-navigation'

export function MaintenanceError() {
  const { t } = useTranslation()
  return (
    <div className='h-svh'>
      <div className='m-auto flex h-full w-full flex-col items-center justify-center gap-2 px-4'>
        <h1 className='text-[7rem] leading-tight font-bold'>503</h1>
        <span className='font-medium'>{t('errors.maintenance_title')}</span>
        <p className='text-center text-muted-foreground'>
          {t('errors.maintenance_desc')}
        </p>
        <div className='mt-6 flex flex-wrap justify-center gap-3'>
          <Button variant='outline' onClick={() => window.location.reload()}>
            {t('errors.check_again')}
          </Button>
          <Button onClick={() => window.location.assign(homePathForSession())}>
            {t('errors.back_to_home')}
          </Button>
        </div>
      </div>
    </div>
  )
}
