import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { useErrorNavigation } from './error-navigation'

export function ForbiddenError() {
  const { goBack, goHome } = useErrorNavigation()
  const { t } = useTranslation()
  return (
    <div className='h-svh'>
      <div className='m-auto flex h-full w-full flex-col items-center justify-center gap-2'>
        <h1 className='text-[7rem] leading-tight font-bold'>403</h1>
        <span className='font-medium'>{t('errors.forbidden_title')}</span>
        <p className='text-center text-muted-foreground'>
          {t('errors.forbidden_desc')}
        </p>
        <div className='mt-6 flex gap-4'>
          <Button variant='outline' onClick={goBack}>
            {t('errors.go_back')}
          </Button>
          <Button onClick={goHome}>
            {t('errors.back_to_home')}
          </Button>
        </div>
      </div>
    </div>
  )
}
