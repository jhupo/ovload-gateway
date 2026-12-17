import { useId } from 'react'
import { Link } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { Checkbox } from '@/components/ui/checkbox'
import type { useAuthConsent } from './use-auth-policy'

export function Consent({
  state,
  from,
}: {
  state: ReturnType<typeof useAuthConsent>
  from: 'sign-in' | 'sign-up'
}) {
  const id = useId()
  const { t } = useTranslation()
  const { locale, requirement, consent, setAccepted } = state
  if (requirement?.kind !== 'required') return null

  if (requirement.documents.length > 0) {
    const terms = requirement.documents.find((doc) => doc.slug === 'terms') ?? requirement.documents[0]
    return (
      <div className='flex min-h-10 flex-wrap items-center gap-x-1.5 text-sm text-muted-foreground'>
        <Checkbox id={id} checked={!!consent} aria-describedby={`${id}-documents`}
          onCheckedChange={(checked) => setAccepted(checked === true)} />
        <label htmlFor={id} className='cursor-pointer'>{t('authConsent.shortAccept')}</label>
        <Link to='/legal/$slug/versions/$releaseId'
          params={{ slug: terms.slug, releaseId: terms.release_id }}
          search={{ lang: locale, from }} target='_blank' rel='noopener noreferrer'
          className='font-medium text-foreground underline underline-offset-4'>
          {terms.titles[locale]}
        </Link>
        <span id={`${id}-documents`} className='sr-only'>
          {requirement.documents.map((doc) => doc.titles[locale]).join(', ')} {t('authConsent.new_tab')}
        </span>
      </div>
    )
  }

  return (
    <div className='min-w-0 text-sm leading-snug text-muted-foreground'>
      <div className='relative isolate grid min-h-11 content-center'>
        <Checkbox
          id={id}
          aria-describedby={`${id}-documents ${id}-new-tab`}
          className='relative z-10 col-start-1 row-start-1 size-5 self-start'
          checked={!!consent}
          onCheckedChange={(checked) => setAccepted(checked === true)}
        />
        <label
          htmlFor={id}
          className='col-start-1 row-start-1 cursor-pointer ps-7 before:absolute before:inset-0'
        >
          {t('authConsent.accept')}
        </label>
      </div>
      <ul
        id={`${id}-documents`}
        role='list'
        className='auth-documents ps-7'
      >
        {requirement.documents.map((doc) => (
          <li key={doc.release_id} className='max-w-full'>
            <Link
              to='/legal/$slug/versions/$releaseId'
              params={{ slug: doc.slug, releaseId: doc.release_id }}
              search={{ lang: locale, from }}
              target='_blank'
              rel='noopener noreferrer'
              className='flex h-full items-center rounded-sm font-medium wrap-anywhere text-primary underline underline-offset-4 outline-none focus-visible:ring-2 focus-visible:ring-ring'
            >
              {doc.titles[locale]}
            </Link>
          </li>
        ))}
      </ul>
      <span id={`${id}-new-tab`} className='sr-only'>
        {t('authConsent.new_tab')}
      </span>
    </div>
  )
}
