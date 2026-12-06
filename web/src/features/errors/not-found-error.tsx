import { useNavigate, useRouter } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { LanguageSwitch } from '@/components/language-switch'
import { ThemeSwitch } from '@/components/theme-switch'

export function NotFoundError() {
  const navigate = useNavigate()
  const { history } = useRouter()
  const { t } = useTranslation()
  return (
    <main className='relative flex min-h-svh flex-col items-center justify-center px-6'>
      <header className='absolute end-6 top-6 flex items-center gap-2'>
        <ThemeSwitch />
        <LanguageSwitch />
      </header>
      <div className='flex w-full max-w-md flex-col items-center justify-center gap-2 text-center'>
        <h1 className='text-[7rem] leading-tight font-bold tracking-tight tabular-nums'>
          404
        </h1>
        <span className='font-medium'>{t('errors.not_found_title')}</span>
        <p className='text-sm text-muted-foreground'>
          {t('errors.not_found_desc')}
        </p>
        <div className='mt-6 flex gap-3'>
          <Button variant='outline' onClick={() => history.go(-1)}>
            {t('errors.go_back')}
          </Button>
          <Button onClick={() => navigate({ to: '/' })}>
            {t('errors.back_to_home')}
          </Button>
        </div>
      </div>
    </main>
  )
}
