import { useDeferredValue, useEffect, useId, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useLocation, useNavigate } from '@tanstack/react-router'
import { Search } from 'lucide-react'
import type { TFunction } from 'i18next'
import type { LegalLocale, LegalSearchEntry } from '@/api/legal'
import { QueryState } from '@/components/query-state'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import type { LegalLocationSearch } from './location'
import { legalQueries } from './query'
import { excerpt, findLegalSections, normalizeLegalSearch } from './search-text'
import { focusLegalHeading, legalScrollBehavior } from './use-reading-position'

function Highlight({ text, query, clip = false }: { text: string; query: string; clip?: boolean }) {
  const { before, hit, after } = excerpt(text, query, clip)
  return <>{before}{hit && <mark>{hit}</mark>}{after}</>
}

export function LegalSearch({ locale, t, search, revision }: {
  locale: LegalLocale
  t: TFunction
  search: LegalLocationSearch
  revision?: number
}) {
  const input = useRef<HTMLInputElement>(null)
  const inputId = useId()
  const pending = useRef<LegalSearchEntry>(null)
  const revalidated = useRef<number>(null)
  const navigate = useNavigate()
  const { pathname, hash } = useLocation()
  const [open, setOpen] = useState(false)
  const [inputValue, setInputValue] = useState('')
  const term = useDeferredValue(normalizeLegalSearch(inputValue.trim()))
  const { data, error, isFetching, refetch } = useQuery({
    ...legalQueries.search(locale, revision),
    enabled: open,
  })
  useEffect(() => {
    if (!open || !data || isFetching || revision === undefined || data.revision >= revision || revalidated.current === revision) return
    revalidated.current = revision
    void refetch()
  }, [data, isFetching, open, refetch, revision])

  const results = useMemo(() => findLegalSections(data?.items ?? [], term), [data, term])

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button type='button' variant='ghost' className='legal-tool min-h-11 min-w-11' aria-label={t('legal.search')}>
          <Search aria-hidden='true' />
          <span className='legal-search-label'>{t('legal.search')}</span>
        </Button>
      </DialogTrigger>
      <DialogContent
        className='legal-search-dialog flex h-[min(80dvh,28rem)] flex-col sm:max-w-xl'
        onOpenAutoFocus={(event) => {
          event.preventDefault()
          input.current?.focus()
        }}
        onCloseAutoFocus={(event) => {
          if (!pending.current) return
          event.preventDefault()
          const { slug, release_id, section_id } = pending.current
          pending.current = null
          if (pathname === `/legal/${slug}/versions/${release_id}` && hash === section_id) {
            focusLegalHeading(section_id, legalScrollBehavior())
            return
          }
          void navigate({
            to: '/legal/$slug/versions/$releaseId',
            params: { slug, releaseId: release_id },
            search,
            hash: section_id,
            hashScrollIntoView: false,
            resetScroll: false,
          })
        }}
      >
        <DialogHeader className='pe-7'>
          <DialogTitle>{t('legal.search')}</DialogTitle>
          <DialogDescription>{t('legal.searchHint')}</DialogDescription>
        </DialogHeader>
        <label className='sr-only' htmlFor={inputId}>{t('legal.searchPlaceholder')}</label>
        <Input
          ref={input}
          id={inputId}
          type='search'
          placeholder={t('legal.searchPlaceholder')}
          maxLength={160}
          value={inputValue}
          onChange={(event) => setInputValue(event.currentTarget.value)}
        />
        {!data && term ? (
          <QueryState error={error} retry={refetch} busy={isFetching} />
        ) : term && (
          <>
            <p className='text-sm text-muted-foreground' role='status'>
              {results.length ? t('legal.searchResults', { count: results.length }) : t('legal.searchEmpty')}
            </p>
            <ul className='legal-search-results min-h-0 overflow-y-auto overscroll-contain'>
              {results.map(({ entry }) => (
                <li key={`${entry.release_id}:${entry.section_id}`}>
                  <Link
                    to='/legal/$slug/versions/$releaseId'
                    params={{ slug: entry.slug, releaseId: entry.release_id }}
                    search={search}
                    hash={entry.section_id}
                    className='legal-search-result'
                    onClick={(event) => {
                      if (event.button !== 0 || event.metaKey || event.altKey || event.ctrlKey || event.shiftKey) return
                      event.preventDefault()
                      pending.current = entry
                      setOpen(false)
                    }}
                  >
                    <span className='text-xs text-muted-foreground'><Highlight text={entry.title} query={term} /></span>
                    <span className='font-medium'><Highlight text={entry.section_title} query={term} /></span>
                    {entry.text && <span className='text-sm text-muted-foreground'><Highlight text={entry.text} query={term} clip /></span>}
                  </Link>
                </li>
              ))}
            </ul>
          </>
        )}
      </DialogContent>
    </Dialog>
  )
}
