import { useState } from 'react'
import { useInfiniteQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import type { TFunction } from 'i18next'
import type { LegalLocale, LegalRelease } from '@/api/legal'
import { QueryState } from '@/components/query-state'
import { Button } from '@/components/ui/button'
import { formatLegalDate } from './date'
import type { LegalLocationSearch } from './location'
import { legalQueries } from './query'

export function LegalDate({ value, locale }: { value: string; locale: LegalLocale }) {
  return <time dateTime={value}>{formatLegalDate(value, locale)}</time>
}

function readingTime(release: LegalRelease) {
  const text = release.sections.map(({ title, markdown }) => `${title} ${markdown}`).join(' ')
  const han = text.match(/\p{Script=Han}/gu)?.length ?? 0
  const words = text.replace(/\p{Script=Han}/gu, '').match(/[\p{L}\p{N}]+/gu)?.length ?? 0
  return Math.max(1, Math.ceil(han / 400 + words / 220))
}

function LegalHistory({ release, current, t, search }: DetailsProps) {
  const { data, error, isFetching, isFetchNextPageError, hasNextPage, fetchNextPage, refetch } = useInfiniteQuery(
    legalQueries.history(release.slug, release.locale)
  )

  if (!data) return <QueryState error={error} retry={refetch} busy={isFetching} />
  const versions = data.pages.flatMap(({ items }) => items)

  return (
    <div className='mt-2 space-y-2'>
      {versions.length ? (
        <ul className='space-y-1'>
          {versions.map((version) => (
            <li key={version.release_id}>
              <Link
                to='/legal/$slug/versions/$releaseId'
                params={{ slug: version.slug, releaseId: version.release_id }}
                search={search}
                resetScroll={false}
                aria-current={version.release_id === release.release_id ? 'page' : undefined}
                className='legal-history-link'
              >
                <span className='font-medium'>{version.version}</span>
                <span className='text-xs text-muted-foreground'>
                  <LegalDate value={version.published_at} locale={release.locale} />
                  {version.release_id === current && <span> · {t('legal.current')}</span>}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      ) : <p className='text-sm text-muted-foreground'>{t('legal.noHistory')}</p>}
      {isFetchNextPageError ? <QueryState error={error} retry={() => fetchNextPage()} busy={isFetching} /> : hasNextPage && (
        <Button size='sm' variant='outline' disabled={isFetching} onClick={() => void fetchNextPage()}>
          {t('legal.moreHistory')}
        </Button>
      )}
    </div>
  )
}

type DetailsProps = {
  release: LegalRelease
  current?: string
  t: TFunction
  search: LegalLocationSearch
  support?: string
}

function supportLink(support: string) {
  if (/^[\w.+-]+@[\w.-]+\.[a-z]{2,}$/i.test(support)) return `mailto:${support}`
  if (/^https?:\/\/\S+$/i.test(support)) return support
}

export function DocumentDetails({ release, current, t, search, support }: DetailsProps) {
  const [historyOpen, setHistoryOpen] = useState(false)
  const contact = support?.trim()
  const contactLink = contact && supportLink(contact)

  return (
    <aside className='legal-details text-sm' aria-label={t('legal.details')}>
      <h2 className='mb-2 font-semibold'>{t('legal.details')}</h2>
      <p>{t('legal.readingTime', { minutes: readingTime(release) })}</p>
      <dl className='mt-3'>
        <dt className='text-xs text-muted-foreground'>{t('legal.category')}</dt>
        <dd>{t('legal.categories.' + release.category)}</dd>
      </dl>
      <details className='mt-4 border-t pt-3' onToggle={(event) => setHistoryOpen(event.currentTarget.open)}>
        <summary className='cursor-pointer font-medium'>{t('legal.history')}</summary>
        {historyOpen && <LegalHistory release={release} current={current} t={t} search={search} />}
      </details>
      {contact && (
        <div className='mt-4 border-t pt-3'>
          <h3 className='font-medium'>{t('legal.help')}</h3>
          {contactLink ? <a href={contactLink} className='legal-text-link'>{contact}</a> : <p>{contact}</p>}
        </div>
      )}
    </aside>
  )
}
