import { Link } from '@tanstack/react-router'
import { Logo } from '@/assets/logo'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { LanguageSwitch } from '@/components/language-switch'
import { ThemeSwitch } from '@/components/theme-switch'
import './auth.css'

export function AuthLayout({
  children,
  action,
  showBrand = true,
}: {
  children: React.ReactNode
  action?: React.ReactNode
  showBrand?: boolean
}) {
  const identity = useSiteIdentity()
  const brand =
    identity.data?.name ||
    (typeof document !== 'undefined' && document.title) ||
    'Ovload Gateway'
  return (
    <main className='auth-page'>
      <header className='absolute end-6 top-6 flex items-center gap-2'>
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
              className='flex items-center gap-2 rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-4 focus-visible:ring-offset-background'
            >
              <Logo aria-hidden='true' />
              <span className='text-xl font-medium tracking-tight'>
                {brand}
              </span>
            </Link>
          </div>
        )}
        {children}
      </div>
    </main>
  )
}
