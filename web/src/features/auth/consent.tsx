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

  const terms = requirement.documents.find((doc) => doc.slug === 'terms') ?? requirement.documents[0]
  if (!terms) return null
  return (
    <div className='flex min-h-11 items-center gap-1.5 text-sm text-muted-foreground'>
      <Checkbox id={id} className='shrink-0' checked={!!consent}
        aria-describedby={`${id}-documents`}
        onCheckedChange={(checked) => setAccepted(checked === true)} />
      <span id={`${id}-documents`} className='min-w-0'>
        <label htmlFor={id} className='cursor-pointer'>{t('authConsent.shortAccept')} </label>
        <Link to='/legal/$slug/versions/$releaseId'
          params={{ slug: terms.slug, releaseId: terms.release_id }}
          search={{ lang: locale, from }} target='_blank' rel='noopener noreferrer'
          className='font-medium text-foreground underline underline-offset-4'>
          {terms.titles[locale]}
        </Link>
        <span className='sr-only'>, {requirement.documents.map((doc) => doc.titles[locale]).join(', ')} {t('authConsent.new_tab')}</span>
      </span>
    </div>
  )
}
