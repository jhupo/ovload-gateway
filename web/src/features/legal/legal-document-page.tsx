import { useEffect, useLayoutEffect, useRef } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useLocation, useNavigate } from '@tanstack/react-router'
import { Rocket } from 'lucide-react'
import type { TFunction } from 'i18next'
import { useTranslation } from 'react-i18next'
import { ApiError } from '@/api/errors'
import { type LegalLocale, type LegalRelease } from '@/api/legal'
import { QueryState } from '@/components/query-state'
import { Button } from '@/components/ui/button'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { LegalArticle } from './article'
import { LegalDesktopContents, LegalMobileContents } from './contents'
import { DocumentDetails, LegalDate } from './document-details'
import { resolveLegalLocale, type LegalLocationSearch } from './location'
import { currentLegalDocument, isInvalidLegalRoute, legalQueries } from './query'
import { LegalTopbar } from './topbar'
import { focusLegalHeading, legalScrollBehavior, useReadingPosition } from './use-reading-position'
import './article.css'
import './reader.css'

type PageProps = { slug?: string; releaseId?: string; pathname: string; search: LegalLocationSearch }

function ReleaseArticle({ release, current, t, search, support, selectSection, backToTop }: {
  release: LegalRelease
  current?: string
  t: TFunction
  search: LegalLocationSearch
  support?: string
  selectSection: (section: string) => void
  backToTop: () => void
}) {
  const body = useRef<HTMLElement>(null)
  const { active, progress, atTop } = useReadingPosition(body, release)
  const isCurrent = current === release.release_id
  const contents = { sections: release.sections, active, progress, t, onSelect: selectSection }

  return (
    <div className='legal-reading-layout'>
      <LegalDesktopContents {...contents} />
      <article className='legal-article' ref={body} lang={release.locale}>
        <header className='legal-heading'>
          <h1 id='_legal-title' tabIndex={-1}>{release.title}</h1>
          <dl className='legal-metadata'>
            <div><dt>{t('legal.version')}</dt><dd>{release.version}</dd></div>
            <div><dt>{t('legal.published')}</dt><dd><LegalDate value={release.published_at} locale={release.locale} /></dd></div>
            <div><dt>{t('legal.effective')}</dt><dd><LegalDate value={release.effective_at} locale={release.locale} /></dd></div>
          </dl>
          {current && (
            <div className='legal-version-state'>
              <span>{isCurrent ? t('legal.current') : t('legal.archived')}</span>
              {!isCurrent && (
                <Link to='/legal/$slug' params={{ slug: release.slug }} search={search} resetScroll={false} className='legal-text-link'>
                  {t('legal.viewCurrent')}
                </Link>
              )}
            </div>
          )}
        </header>
        <DocumentDetails release={release} current={current} t={t} search={search} support={support} />
        <LegalArticle sections={release.sections} />
      </article>
      <div className='legal-reader-actions'>
        <LegalMobileContents {...contents} />
        <Button type='button' variant='outline' size='icon' className='legal-back-to-top size-11 rounded-full' aria-label={t('legal.backToTop')} title={t('legal.backToTop')} hidden={atTop} onClick={backToTop}>
          <Rocket aria-hidden='true' />
        </Button>
      </div>
    </div>
  )
}

export function LegalDocumentPage({ slug, releaseId, pathname, search }: PageProps) {
  const { i18n } = useTranslation()
  const identity = useSiteIdentity()
  const navigate = useNavigate()
  const hash = useLocation({
    select: (location) => location.pathname.replace(/\/$/, '') === pathname.replace(/\/$/, '') ? location.hash : '',
  })
  const locale = resolveLegalLocale(search.lang, i18n.resolvedLanguage)
  const t = i18n.getFixedT(locale)
  const viewSearch = { lang: locale, from: search.from }
  const brand = identity.data?.name || t('app.title')
  const catalog = useQuery(legalQueries.catalog(locale))
  const documents = catalog.data?.items ?? []
  const current = currentLegalDocument(documents, slug)
  const activeSlug = slug ?? current?.slug
  const activeId = releaseId ?? current?.release_id
  const invalid = isInvalidLegalRoute({ slug, releaseId })
  const version = useQuery({
    ...legalQueries.release(activeSlug ?? '', activeId ?? '', locale),
    enabled: !!(activeSlug && activeId && !invalid),
  })
  const release = version.data
  const selectedSection = useRef<string>(null)
  const visibleDocument = useRef<string>(undefined)
  const notFound = invalid || (version.error instanceof ApiError && version.error.status === 404) ||
    (!!slug && !releaseId && !!catalog.data && !current)
  const empty = !slug && !!catalog.data && !catalog.data.items.length
  const documentKey = release && !notFound && !empty ? `${slug ?? ''}:${releaseId ?? ''}:${release.release_id}` : undefined
  const releaseLocale = release?.locale

  useLayoutEffect(() => {
    const documentChanged = visibleDocument.current !== documentKey
    if (hash && documentKey) {
      const behavior = !documentChanged && selectedSection.current === hash ? legalScrollBehavior() : 'instant'
      focusLegalHeading(hash, behavior)
    } else if ((documentChanged && documentKey) || notFound || empty) {
      window.scrollTo({ top: 0, behavior: 'instant' })
    }
    selectedSection.current = null
    visibleDocument.current = documentKey
  }, [documentKey, hash, releaseLocale, notFound, empty])

  useEffect(() => {
    const oldTitle = document.title
    const title = release?.title ?? current?.title ?? t('legal.center')
    const archived = release && current && release.release_id !== current.release_id
    document.title = `${title}${archived ? ` (${release.version})` : ''} · ${brand}`
    return () => { document.title = oldTitle }
  }, [brand, current, release, t])

  function visit(lang: LegalLocale, section: string, replace = false) {
    const search = { lang, from: viewSearch.from }
    const options = { search, hash: section, resetScroll: false, hashScrollIntoView: false, replace }
    if (slug && releaseId) {
      void navigate({ to: '/legal/$slug/versions/$releaseId', params: { slug, releaseId }, ...options })
    } else if (slug) {
      void navigate({ to: '/legal/$slug', params: { slug }, ...options })
    } else {
      void navigate({ to: '/legal', ...options })
    }
  }

  function backToTop() {
    if (hash) visit(locale, '', true)
    document.getElementById('_legal-title')?.focus({ preventScroll: true })
    window.scrollTo({ top: 0, behavior: legalScrollBehavior() })
  }

  function selectSection(section: string) {
    if (hash === section) {
      focusLegalHeading(section, legalScrollBehavior())
      return
    }
    selectedSection.current = section
    visit(locale, section)
  }

  return (
    <div className='legal-page' lang={locale}>
      <a href='#_legal-main' className='legal-skip' onClick={(event) => {
        event.preventDefault()
        focusLegalHeading(release ? '_legal-title' : '_legal-main')
      }}>{t('legal.skip')}</a>
      <LegalTopbar
        brand={brand}
        logo={identity.data?.logo_url}
        documents={documents}
        slug={activeSlug}
        search={viewSearch}
        t={t}
        revision={catalog.data?.revision}
        changeLocale={(next) => {
          if (locale === next) return false
          visit(next, hash)
          return !!hash
        }}
      />
      <main className='legal-main' id='_legal-main' tabIndex={-1}>
        {notFound || empty ? (
          <div className='legal-message'>
            <h1>{empty ? t('legal.indexEmpty') : t('legal.missing')}</h1>
            {!empty && <Link to='/legal' search={viewSearch} resetScroll={false} className='legal-text-link'>{t('legal.backToCenter')}</Link>}
          </div>
        ) : release ? (
          <ReleaseArticle
            key={`${release.slug}:${release.release_id}:${release.locale}`}
            release={release}
            current={current?.release_id}
            t={t}
            search={viewSearch}
            support={identity.data?.support}
            selectSection={selectSection}
            backToTop={backToTop}
          />
        ) : (
          <div className='legal-message'>
            {activeId ? <QueryState error={version.error} retry={version.refetch} busy={version.isFetching} /> :
              <QueryState error={catalog.error} retry={catalog.refetch} busy={catalog.isFetching} />}
          </div>
        )}
      </main>
    </div>
  )
}
