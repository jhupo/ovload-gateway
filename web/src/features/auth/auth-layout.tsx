import { Link } from '@tanstack/react-router'
import { Logo } from '@/assets/logo'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { LanguageSwitch } from '@/components/language-switch'
import { ThemeSwitch } from '@/components/theme-switch'
import './auth.css'

export function AuthLayout({
  children,
  action,
  footer,
  showBrand = true,
}: {
  children: React.ReactNode
  action?: React.ReactNode
  footer?: React.ReactNode
  showBrand?: boolean
}) {
  const identity = useSiteIdentity()
  const brand =
    identity.data?.name ||
    (typeof document !== 'undefined' && document.title) ||
    'Ovload Gateway'
  const subtitle = identity.data?.subtitle?.trim() || ''
  const logoUrl = identity.data?.logo_url ?? null

  return (
    <main className='auth-page'>
      <header className='fixed end-4 top-4 z-20 flex items-center gap-2 sm:end-6 sm:top-6'>
        {action}
        <ThemeSwitch />
        <LanguageSwitch />
      </header>
      <div className='auth-surface'>
        {showBrand && (
          <div className='auth-brand'>
            <Link
              to='/'
              aria-label={brand}
              className='group flex flex-col items-center gap-2.5 rounded-xl outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-4 focus-visible:ring-offset-background'
            >
              <span className='flex size-12 items-center justify-center overflow-hidden rounded-2xl border border-border/60 bg-slate-950 text-white shadow-md transition-transform group-hover:scale-[1.03] dark:border-border/80 dark:bg-slate-900'>
                {logoUrl ? (
                  <img
                    src={logoUrl}
                    alt={brand}
                    className='size-9 object-contain'
                  />
                ) : (
                  <Logo className='size-7' aria-hidden='true' />
                )}
              </span>
              <span className='text-2xl font-bold tracking-tight text-blue-600 dark:text-blue-400'>
                {brand}
              </span>
            </Link>
            {subtitle && (
              <p className='text-xs text-muted-foreground'>{subtitle}</p>
            )}
          </div>
        )}
        {children}
        {footer && (
          <div className='text-center text-xs text-muted-foreground'>
            {footer}
          </div>
        )}
        <p className='text-center text-[11px] text-muted-foreground/70'>
          © {new Date().getFullYear()} {brand}. All rights reserved.
        </p>
      </div>
    </main>
  )
}
