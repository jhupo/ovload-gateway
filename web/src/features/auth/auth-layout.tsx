import { Link } from '@tanstack/react-router'
import { useEffect, useId, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Logo } from '@/assets/logo'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { LanguageSwitch } from '@/components/language-switch'
import { ThemeSwitch } from '@/components/theme-switch'
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import './auth.css'

export function AuthLayout({
  title,
  description,
  compact = false,
  children,
  footer,
}: {
  title: string
  description?: string
  compact?: boolean
  children: React.ReactNode
  footer?: { text: string; to: '/sign-in' | '/sign-up'; label: string }
}) {
  const { t } = useTranslation()
  const identity = useSiteIdentity()
  const subtitleId = useId()
  const brand = identity.data?.name || (identity.isPending ? '' : 'Ovload Gateway')
  const subtitle = identity.data?.subtitle?.trim()
  const logoUrl = identity.data?.logo_url
  const [logo, setLogo] = useState<{ url: string; loaded: boolean }>()
  const logoPending = logoUrl && logo?.url !== logoUrl
  useEffect(() => {
    const previous = document.title
    document.title = brand ? `${title} · ${brand}` : title
    return () => { document.title = previous }
  }, [title, brand])

  return (
    <main className='auth-page' data-compact={compact || undefined}>
      <div className='auth-surface'>
        <header className='auth-header'>
          <Link
            to='/'
            preload={false}
            aria-label={brand || t('common.loading')}
            aria-describedby={subtitle ? subtitleId : undefined}
            className='auth-brand rounded-xl outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-4 focus-visible:ring-offset-background'
          >
            {!brand ? (
              <Skeleton className='auth-brand-mark rounded-2xl' />
            ) : logoUrl && (logoPending || logo?.loaded) ? (
              <div className='auth-brand-mark relative'>
                {logoPending && <Skeleton className='absolute inset-0 rounded-2xl' />}
                <img
                  src={logoUrl}
                  onLoad={() => setLogo({ url: logoUrl, loaded: true })}
                  onError={() => setLogo({ url: logoUrl, loaded: false })}
                  alt=''
                  className='size-full object-contain'
                />
              </div>
            ) : (
              <span className='auth-brand-mark grid place-items-center rounded-2xl bg-slate-950 text-white dark:bg-slate-900'>
                <Logo aria-hidden='true' />
              </span>
            )}
            <div className='auth-brand-copy'>
              <div className='auth-brand-name font-bold tracking-tight text-blue-600 dark:text-blue-400'>
                {brand || <Skeleton className='h-[1.2em] w-28 max-w-full' />}
              </div>
              {subtitle && (
                <span
                  id={subtitleId}
                  className='auth-brand-subtitle text-xs text-muted-foreground'
                >
                  {subtitle}
                </span>
              )}
            </div>
          </Link>
          <div className='auth-controls'>
            <ThemeSwitch />
            <LanguageSwitch />
          </div>
        </header>
        <Card className='auth-card rounded-2xl py-7'>
          <CardHeader className='grid-rows-none gap-2 px-7 text-start sm:text-center'>
            <h1 className='text-xl leading-tight font-bold tracking-tight'>{title}</h1>
            {description && <CardDescription className='text-xs'>{description}</CardDescription>}
          </CardHeader>
          <CardContent className='px-7'>{children}</CardContent>
        </Card>
        <footer className='auth-footer'>
          {footer && (
            <div className='text-center text-xs text-muted-foreground'>
              {footer.text}{' '}
              <Link
                to={footer.to}
                preload={false}
                className='inline-flex min-h-11 items-center font-medium text-primary underline-offset-4 hover:underline max-sm:underline sm:min-h-0'
              >
                {footer.label}
              </Link>
            </div>
          )}
          <div className='mt-auto text-center text-[11px] text-muted-foreground'>
            {brand ? `© ${new Date().getFullYear()} ${brand}. ${t('auth.copyright')}` : <Skeleton className='mx-auto h-4 w-48' />}
          </div>
        </footer>
      </div>
    </main>
  )
}
