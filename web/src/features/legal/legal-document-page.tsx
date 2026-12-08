import { Link } from '@tanstack/react-router'
import { ArrowLeft, Calendar, FileText } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import ReactMarkdown from 'react-markdown'
import { Logo } from '@/assets/logo'
import { cn } from '@/lib/utils'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { Button } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import { LanguageSwitch } from '@/components/language-switch'
import { ThemeSwitch } from '@/components/theme-switch'
import { useAuthPolicy } from '@/features/auth/use-auth-policy'
import '@/features/auth/auth.css'

export function LegalDocumentPage({ slug }: { slug: string }) {
  const { t } = useTranslation()
  const identity = useSiteIdentity()
  const policy = useAuthPolicy()

  const brand =
    identity.data?.name ||
    (typeof document !== 'undefined' && document.title) ||
    'Ovload Gateway'
  const logoUrl = identity.data?.logo_url ?? null
  const agreement = policy.data?.agreement
  const documents = agreement?.documents ?? []
  const normalizedSlug = slug.trim().toLowerCase()
  const activeDoc = documents.find(
    (doc) => doc.slug.trim().toLowerCase() === normalizedSlug
  )

  return (
    <div className='auth-page !justify-start !pt-0'>
      <header className='sticky top-0 z-20 w-full border-b border-border/60 bg-background/80 backdrop-blur-md'>
        <div className='mx-auto flex h-14 max-w-4xl items-center justify-between gap-4 px-4 sm:px-6'>
          <Link
            to='/sign-in'
            className='flex items-center gap-2.5 rounded-md outline-none focus-visible:ring-2 focus-visible:ring-ring'
          >
            <span className='flex size-8 items-center justify-center overflow-hidden rounded-lg border border-border/60 bg-card shadow-xs'>
              {logoUrl ? (
                <img
                  src={logoUrl}
                  alt={brand}
                  className='size-6 object-contain'
                />
              ) : (
                <Logo className='size-5' aria-hidden='true' />
              )}
            </span>
            <span className='text-sm font-semibold tracking-tight text-foreground'>
              {brand}
            </span>
          </Link>
          <div className='flex items-center gap-2'>
            <Button asChild variant='ghost' size='sm' className='h-8 gap-1.5 text-xs'>
              <Link to='/sign-in'>
                <ArrowLeft className='size-3.5' aria-hidden='true' />
                {t('auth.back_to_login')}
              </Link>
            </Button>
            <ThemeSwitch />
            <LanguageSwitch />
          </div>
        </div>
      </header>

      <main className='relative z-10 mx-auto w-full max-w-4xl flex-1 px-4 py-8 sm:px-6 sm:py-10'>
        {documents.length > 1 && (
          <nav
            aria-label={t('generalSettings.agreement')}
            className='mb-6 flex flex-wrap gap-2'
          >
            {documents.map((doc) => {
              const isActive =
                doc.slug.trim().toLowerCase() === normalizedSlug
              return (
                <Link
                  key={doc.id}
                  to='/legal/$slug'
                  params={{ slug: doc.slug }}
                  className={cn(
                    'inline-flex items-center gap-1.5 rounded-full border px-3.5 py-1.5 text-xs font-medium transition-colors',
                    isActive
                      ? 'border-blue-600 bg-blue-600 text-white shadow-xs dark:border-blue-500 dark:bg-blue-600'
                      : 'border-border/70 bg-card/80 text-muted-foreground hover:border-border hover:bg-accent hover:text-foreground'
                  )}
                >
                  <FileText className='size-3.5 shrink-0' aria-hidden='true' />
                  {doc.title}
                </Link>
              )
            })}
          </nav>
        )}

        <article className='auth-card rounded-2xl border p-6 sm:p-10'>
          {policy.isLoading && !policy.data ? (
            <div className='space-y-4'>
              <Skeleton className='h-8 w-56' />
              <Skeleton className='h-4 w-36' />
              <div className='space-y-2.5 pt-4'>
                <Skeleton className='h-4 w-full' />
                <Skeleton className='h-4 w-11/12' />
                <Skeleton className='h-4 w-4/5' />
              </div>
            </div>
          ) : activeDoc ? (
            <>
              <header className='border-b border-border/60 pb-5'>
                <h1 className='text-2xl font-bold tracking-tight text-foreground sm:text-3xl'>
                  {activeDoc.title}
                </h1>
                {agreement?.updated && (
                  <p className='mt-2.5 inline-flex items-center gap-1.5 text-xs text-muted-foreground'>
                    <Calendar className='size-3.5' aria-hidden='true' />
                    <time dateTime={agreement.updated}>
                      {t('legal.updated_at', { date: agreement.updated })}
                    </time>
                  </p>
                )}
              </header>
              <div className='mt-6 space-y-4 text-sm leading-7 text-foreground/90 [&_a]:text-blue-600 [&_a]:underline [&_a]:underline-offset-4 dark:[&_a]:text-blue-400 [&_blockquote]:border-s-2 [&_blockquote]:border-border [&_blockquote]:ps-4 [&_blockquote]:text-muted-foreground [&_code]:rounded [&_code]:bg-muted [&_code]:px-1.5 [&_code]:py-0.5 [&_code]:font-mono [&_code]:text-xs [&_h1]:mt-6 [&_h1]:text-xl [&_h1]:font-bold [&_h2]:mt-6 [&_h2]:text-lg [&_h2]:font-semibold [&_h3]:mt-5 [&_h3]:text-base [&_h3]:font-semibold [&_hr]:border-border/60 [&_li]:ms-5 [&_ol]:list-decimal [&_ol]:space-y-1.5 [&_p]:break-words [&_ul]:list-disc [&_ul]:space-y-1.5'>
                {activeDoc.content.trim() ? (
                  <ReactMarkdown skipHtml>{activeDoc.content}</ReactMarkdown>
                ) : (
                  <p className='text-muted-foreground'>
                    {t('legal.empty_content')}
                  </p>
                )}
              </div>
            </>
          ) : (
            <div className='py-12 text-center'>
              <div className='mx-auto mb-3 flex size-12 items-center justify-center rounded-xl bg-muted text-muted-foreground'>
                <FileText className='size-6' aria-hidden='true' />
              </div>
              <h1 className='text-lg font-semibold text-foreground'>
                {t('legal.not_found_title')}
              </h1>
              <p className='mt-1.5 text-sm text-muted-foreground'>
                {t('legal.not_found_desc')}
              </p>
              <Button asChild className='mt-6 bg-blue-600 text-white hover:bg-blue-700'>
                <Link to='/sign-in'>{t('auth.back_to_login')}</Link>
              </Button>
            </div>
          )}
        </article>

        <footer className='mt-8 text-center text-xs text-muted-foreground/75'>
          © {new Date().getFullYear()} {brand}. All rights reserved.
        </footer>
      </main>
    </div>
  )
}
