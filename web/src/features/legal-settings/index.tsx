import { useId, useMemo, useState } from 'react'
import { useInfiniteQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { getCoreRowModel, useReactTable, type ColumnDef } from '@tanstack/react-table'
import { ExternalLink, Eye, FileCode2, FileText, Globe, Plus, ShieldCheck, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { legalAdminApi } from '@/api/legal-admin'
import type { LegalLocale } from '@/api/legal'
import { DataTableFrame } from '@/components/data-table'
import { FieldLayout, fieldControlProps } from '@/components/field-layout'
import { QueryState } from '@/components/query-state'
import { RequestErrorToast } from '@/components/request-error-toast'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Separator } from '@/components/ui/separator'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Textarea } from '@/components/ui/textarea'
import { LegalArticle } from '@/features/legal/article'
import '@/features/legal/article.css'
import { markdownToSections } from './markdown'
import { legalDocumentLimit, type LegalCardDraft, type useLegalSettings } from './use-legal-settings'

type Settings = ReturnType<typeof useLegalSettings>

export function LegalSettingsContent({ owner, settings, blocked }: {
  owner: string
  settings: Settings
  blocked: boolean
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`legalSettings.${key}`)
  const [view, setView] = useState('documents')
  const [locale, setLocale] = useState<LegalLocale>(i18n.language.startsWith('zh') ? 'zh' : 'en')
  const readOnly = blocked || settings.editingLocked || settings.issue === 'conflict'
  return (
    <Tabs value={view} onValueChange={setView} className='min-w-0 gap-4'>
      <div className='flex flex-wrap items-center justify-between gap-3'>
        <div className='flex min-w-0 flex-wrap items-center gap-3'>
          <h2 className='text-base font-semibold'>{tr('title')}</h2>
          <TabsList aria-label={tr('title')}>
            <TabsTrigger value='documents'>{tr('documents')}</TabsTrigger>
            <TabsTrigger value='acceptances'>{tr('acceptances')}</TabsTrigger>
          </TabsList>
        </div>
        <div className='flex flex-wrap items-center gap-2'>
          {view === 'documents' && (
            <div className='inline-flex gap-0.5 rounded-md bg-muted p-0.5' role='group' aria-label={tr('locale')}>
              {(['zh', 'en'] as const).map((language) => (
                <Button key={language} type='button' size='xs' variant={locale === language ? 'outline' : 'ghost'}
                  aria-pressed={locale === language} onClick={() => setLocale(language)}>
                  {tr(`editLanguages.${language}`)}
                </Button>
              ))}
            </div>
          )}
          <Button asChild variant='outline' size='sm'>
            <Link to='/legal'><ExternalLink aria-hidden='true' />{tr('openReader')}</Link>
          </Button>
          {view === 'documents' && (
            <Button type='button' variant='outline' size='sm'
              disabled={readOnly || settings.items.length >= legalDocumentLimit} onClick={settings.add}>
              <Plus aria-hidden='true' />{tr('newDocument')}
            </Button>
          )}
        </div>
      </div>
      <Separator />
      <TabsContent value='documents' forceMount className='min-w-0 data-[state=inactive]:hidden'>
        <form
          id='legal-settings-form'
          noValidate
          onSubmit={(event) => {
            event.preventDefault()
            if (!blocked) {
              setView('documents')
              void settings.save()
            }
          }}
        >
          {!settings.ready ? (
            <QueryState variant='form' error={settings.loadError} retry={settings.reload} busy={settings.loading} />
          ) : (
            <div className='space-y-4'>
              {settings.issue === 'conflict' && (
                <RequestErrorToast message={tr('publicationErrors.publication_conflict')}
                  retry={settings.reload} busy={settings.loading} />
              )}
              {settings.issue === 'documentLimit' && (
                <p role='alert' className='text-sm text-destructive'>{tr('documentLimit')}</p>
              )}
              {settings.items.length === 0 && <p className='text-sm text-muted-foreground'>{tr('empty')}</p>}
              {settings.items.map((item) => (
                <DocumentCard key={item.id} item={item} locale={locale} settings={settings} disabled={readOnly} />
              ))}
            </div>
          )}
        </form>
      </TabsContent>
      <TabsContent value='acceptances' className='min-w-0'>
        <Acceptances owner={owner} />
      </TabsContent>
    </Tabs>
  )
}

function DocumentCard({ item, locale, settings, disabled }: {
  item: LegalCardDraft
  locale: LegalLocale
  settings: Settings
  disabled: boolean
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`legalSettings.${key}`)
  const id = useId()
  const [preview, setPreview] = useState(false)
  const { slug, titles, markdown, currentReleaseId } = item
  const otherLocale = locale === 'zh' ? 'en' : 'zh'
  const title = titles[locale].trim() || titles[otherLocale].trim()
  const previewLocale = markdown[locale].trim() ? locale : otherLocale
  const markdownError = settings.errors[item.id]?.markdown
  const titleError = settings.errors[item.id]?.title
  const slugError = settings.errors[item.id]?.slug
  const showPreview = preview && !markdownError
  const Icon = slug === 'terms' ? FileText : slug === 'usage-policy' ? ShieldCheck
    : slug === 'supported-regions' ? Globe : FileCode2
  return (
    <section className='min-w-0 space-y-4 rounded-xl border bg-card p-5'>
      <div className='flex flex-wrap items-center justify-between gap-3'>
        <div className='flex min-w-0 items-center gap-3'>
          <span className='flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted/60 text-muted-foreground'>
            <Icon className='size-4' aria-hidden='true' />
          </span>
          <div className='min-w-0 space-y-0.5'>
            <h3 className='truncate text-sm font-semibold'>{title || tr('newDocument')}</h3>
            <div className='truncate font-mono text-xs text-muted-foreground'>/legal/{slug || '...'}</div>
          </div>
        </div>
        <div className='flex flex-wrap items-center gap-1'>
          <label className='me-2 inline-flex items-center gap-2 text-xs font-medium'>
            <Checkbox checked={settings.requiredIds.includes(item.id)} disabled={disabled || !slug}
              onCheckedChange={(checked) => settings.setRequired(item.id, checked === true)} />
            {tr('required')}
          </label>
          {currentReleaseId && (
            <Button asChild size='icon-sm' variant='ghost'>
              <Link to='/legal/$slug' params={{ slug }} title={tr('openReader')} aria-label={tr('openReader')}>
                <ExternalLink aria-hidden='true' />
              </Link>
            </Button>
          )}
          <Button type='button' size='icon-sm' variant={showPreview ? 'secondary' : 'ghost'}
            aria-pressed={showPreview} aria-label={tr('preview')} title={tr('preview')}
            disabled={!!markdownError} onClick={() => setPreview(!preview)}>
            <Eye aria-hidden='true' />
          </Button>
          {!currentReleaseId && (
            <Button type='button' size='icon-sm' variant='ghost' disabled={disabled}
              aria-label={tr('removeDocument')} title={tr('removeDocument')} onClick={() => settings.remove(item)}>
              <Trash2 aria-hidden='true' />
            </Button>
          )}
        </div>
      </div>
      <fieldset disabled={disabled} className='grid min-w-0 gap-4 sm:grid-cols-2'>
        <FieldLayout id={`${id}-title`} label={tr('documentTitle')} error={titleError && tr(titleError)}>
          <Input {...fieldControlProps(`${id}-title`, titleError)} value={titles[locale]} maxLength={240}
            onChange={(event) => settings.update({ ...item, titles: { ...titles, [locale]: event.target.value } })} />
          {titleError && <p className='text-xs text-destructive'>{tr(titleError)}</p>}
        </FieldLayout>
        <FieldLayout id={`${id}-slug`} label={tr('slug')} error={slugError && tr(slugError)}>
          <div className='flex h-9 items-center overflow-hidden rounded-md border border-input bg-transparent shadow-xs focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/50 has-aria-invalid:border-destructive'>
            <span className='flex h-full items-center border-r bg-muted/40 px-3 font-mono text-xs text-muted-foreground select-none'>/legal/</span>
            <Input {...fieldControlProps(`${id}-slug`, slugError)} className='h-full min-w-0 flex-1 rounded-none border-0 px-3 font-mono shadow-none focus-visible:ring-0'
              value={slug} maxLength={80} readOnly={settings.isPersisted(item.id)} spellCheck={false}
              onChange={(event) => settings.update({ ...item, slug: event.target.value })} />
          </div>
          {slugError && <p className='text-xs text-destructive'>{tr(slugError)}</p>}
        </FieldLayout>
        {showPreview ? (
          <article className='min-w-0 sm:col-span-2' lang={previewLocale}>
            <LegalArticle sections={markdownToSections(markdown[previewLocale], titles[previewLocale].trim() || title).map((section, index) => ({
              ...section,
              id: `${id}-section-${index + 1}`,
            }))} />
          </article>
        ) : (
          <FieldLayout id={`${id}-markdown`} className='sm:col-span-2' label={tr('markdown')} error={markdownError && tr(markdownError)}>
            <Textarea {...fieldControlProps(`${id}-markdown`, markdownError)} rows={8}
              className='field-sizing-fixed font-mono text-sm leading-relaxed' value={markdown[locale]}
              onChange={(event) => settings.update({ ...item, markdown: { ...markdown, [locale]: event.target.value } })} />
            {markdownError && <p className='text-xs text-destructive'>{tr(markdownError)}</p>}
          </FieldLayout>
        )}
      </fieldset>
    </section>
  )
}

function Acceptances({ owner }: { owner: string }) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`legalSettings.${key}`)
  const query = useInfiniteQuery({
    queryKey: ['legal-admin', owner, 'acceptances'],
    queryFn: ({ pageParam, signal }) => legalAdminApi.acceptances(pageParam, signal),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page) => page.next_cursor ?? undefined,
  })
  const language = i18n.language
  const items = useMemo(() => {
    const time = new Intl.DateTimeFormat(language, {
      dateStyle: 'medium',
      timeStyle: 'short',
    })
    return (query.data?.pages.flatMap((page) => page.items) ?? []).map(
      (record) => ({
        id: record.id,
        values: [
          <time dateTime={record.accepted_at}>
            {time.format(new Date(record.accepted_at))}
          </time>,
          <Badge variant='secondary'>
            {t(`legalSettings.events.${record.event}`, { defaultValue: record.event })}
          </Badge>,
          record.locale ? t(`legalSettings.languages.${record.locale}`) : '\u2014',
          <code>{record.user_id}</code>,
          <code>{record.set_id ?? record.legacy_revision ?? '\u2014'}</code>,
        ],
      })
    )
  }, [query.data, language, t])
  const headings = ['time', 'event', 'locale', 'user', 'setRevision']
  const columns: ColumnDef<(typeof items)[number]>[] = headings.map((key, index) => ({
    id: key,
    accessorFn: (item) => item.values[index],
    cell: ({ row }) => row.original.values[index],
    header: tr(key),
    meta: { tdClassName: 'wrap-anywhere' },
  }))
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: items,
    columns,
    getRowId: (item) => item.id,
    getCoreRowModel: getCoreRowModel(),
    manualPagination: true,
    autoResetPageIndex: false,
    enableSorting: false,
  })
  return (
    <DataTableFrame
      table={table}
      label={tr('acceptances')}
      columnSizing='content'
      empty={tr('noAcceptances')}
      loading={query.isPending}
      error={query.error && (
        <QueryState error={query.error} retry={query.data ? query.fetchNextPage : query.refetch} busy={query.isFetching} />
      )}
      mobile={({ values }) => (
        <dl className='space-y-1 text-sm'>
          {headings.map((key, index) => (
            <div key={key} className='grid grid-cols-[minmax(0,5.5rem)_minmax(0,1fr)] gap-2'>
              <dt className='wrap-anywhere text-muted-foreground'>{tr(key)}</dt>
              <dd className='wrap-anywhere'>{values[index]}</dd>
            </div>
          ))}
        </dl>
      )}
      pagination={query.hasNextPage ? (
        <div className='flex justify-end'>
          <Button variant='outline' disabled={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()}>
            {tr('loadMore')}
          </Button>
        </div>
      ) : null}
    />
  )
}
