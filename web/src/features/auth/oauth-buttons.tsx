import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { apiRequest } from '@/api/client'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { useAuthPolicy } from './use-auth-policy'

function GitHubIcon() {
  return (
    <svg viewBox='0 0 24 24' className='size-4 shrink-0 fill-current' aria-hidden='true'>
      <path d='M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.58.11.79-.25.79-.56 0-.28-.01-1.02-.02-2-3.2.7-3.88-1.54-3.88-1.54-.52-1.33-1.28-1.69-1.28-1.69-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.77 2.7 1.26 3.36.96.1-.75.4-1.26.73-1.55-2.56-.29-5.25-1.28-5.25-5.7 0-1.26.45-2.29 1.19-3.1-.12-.29-.52-1.47.11-3.06 0 0 .97-.31 3.18 1.18a11.05 11.05 0 0 1 5.79 0c2.21-1.49 3.18-1.18 3.18-1.18.63 1.59.23 2.77.11 3.06.74.81 1.19 1.84 1.19 3.1 0 4.43-2.7 5.41-5.27 5.69.41.36.78 1.07.78 2.16 0 1.56-.01 2.82-.01 3.2 0 .31.21.68.8.56A11.51 11.51 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5Z' />
    </svg>
  )
}

function GoogleIcon() {
  return (
    <svg viewBox='0 0 24 24' className='size-4 shrink-0' aria-hidden='true'>
      <path fill='#4285F4' d='M23.49 12.27c0-.79-.07-1.54-.19-2.27H12v4.51h6.47a5.53 5.53 0 0 1-2.4 3.63v3h3.88c2.27-2.09 3.54-5.17 3.54-8.87Z' />
      <path fill='#34A853' d='M12 24c3.24 0 5.95-1.08 7.93-2.91l-3.88-3c-1.08.72-2.45 1.15-4.05 1.15-3.12 0-5.77-2.11-6.72-4.96H1.29v3.09A12 12 0 0 0 12 24Z' />
      <path fill='#FBBC05' d='M5.28 14.28A7.2 7.2 0 0 1 4.9 12c0-.79.14-1.56.38-2.28V6.63H1.29A12 12 0 0 0 0 12c0 1.94.46 3.77 1.29 5.37l3.99-3.09Z' />
      <path fill='#EA4335' d='M12 4.75c1.77 0 3.35.61 4.6 1.8l3.42-3.42C17.95 1.19 15.24 0 12 0A12 12 0 0 0 1.29 6.63l3.99 3.09c.95-2.85 3.6-4.97 6.72-4.97Z' />
    </svg>
  )
}

function LinuxDoIcon() {
  return (
    <svg viewBox='0 0 24 24' className='size-4 shrink-0' aria-hidden='true'>
      <circle cx='12' cy='12' r='10' fill='#1c1c1e' />
      <path d='M3.2 9h17.6a9.8 9.8 0 0 1 0 6H3.2a9.8 9.8 0 0 1 0-6Z' fill='#f5f5f5' />
      <path d='M5.2 15h13.6a9.8 9.8 0 0 1-13.6 0Z' fill='#f5b800' />
    </svg>
  )
}

export function OAuthButtons({
  consent,
  email,
  displayName,
}: {
  consent: number | null
  email?: string
  displayName?: string
}) {
  const { t } = useTranslation()
  const policy = useAuthPolicy()
  const [pending, setPending] = useState(false)
  const providers = policy.data?.oauth_providers ?? []
  if (!providers.length) return null

  const primaryRow = providers.filter(
    (p) => p === 'github' || p === 'google'
  )
  const extraProviders = providers.filter(
    (p) => p !== 'github' && p !== 'google'
  )

  const disabled =
    pending ||
    Boolean(
      policy.data?.agreement?.enabled && consent !== policy.data.revision
    )

  async function startOAuth(provider: string) {
    setPending(true)
    try {
      const { data } = await apiRequest<{ authorization_url: string }>(
        'customer',
        `/auth/oauth/${provider}/start`,
        {
          method: 'POST',
          public: true,
          body: {
            email: email || undefined,
            display_name: displayName || undefined,
            consent_revision: consent,
            invitation_code:
              new URLSearchParams(window.location.search).get('ref') ||
              undefined,
          },
        }
      )
      window.location.assign(data.authorization_url)
    } catch (e) {
      setPending(false)
      toast.error(e instanceof Error ? e.message : t('auth.error'))
    }
  }

  return (
    <div className='space-y-3 pt-1'>
      <div className='relative flex items-center'>
        <div className='flex-1 border-t border-border/70' />
        <span className='px-3 text-[11px] text-muted-foreground'>
          {t('auth.or_continue_with')}
        </span>
        <div className='flex-1 border-t border-border/70' />
      </div>

      <div className='space-y-2.5'>
        {primaryRow.length > 0 && (
          <div
            className={cn(
              'grid gap-2.5',
              primaryRow.length >= 2 ? 'grid-cols-2' : 'grid-cols-1'
            )}
          >
            {primaryRow.map((provider) => (
              <Button
                key={provider}
                type='button'
                variant='outline'
                className='h-10 rounded-lg border-border/80 bg-background/70 text-xs font-medium hover:bg-accent'
                disabled={disabled}
                onClick={() => void startOAuth(provider)}
              >
                {provider === 'github' ? <GitHubIcon /> : <GoogleIcon />}
                <span>{provider === 'github' ? 'GitHub' : 'Google'}</span>
              </Button>
            ))}
          </div>
        )}

        {extraProviders.map((provider) => (
          <Button
            key={provider}
            type='button'
            variant='outline'
            className='h-10 w-full rounded-lg border-border/80 bg-background/70 text-xs font-medium hover:bg-accent'
            disabled={disabled}
            onClick={() => void startOAuth(provider)}
          >
            <LinuxDoIcon />
            <span>
              {provider === 'linuxdo'
                ? t('auth.sign_in_with_linuxdo')
                : provider}
            </span>
          </Button>
        ))}
      </div>
    </div>
  )
}
