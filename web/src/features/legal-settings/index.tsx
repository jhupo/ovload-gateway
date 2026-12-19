import { RequestErrorToast } from '@/components/request-error-toast'
import { useEffect, useMemo, useState } from 'react'
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useBlocker } from '@tanstack/react-router'
import { getCoreRowModel, useReactTable, type ColumnDef } from '@tanstack/react-table'
import { ArrowDown, ArrowUp, ExternalLink, FileText, Plus, Send } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { legalAdminApi, type LegalDocument, type LegalDraftInput } from '@/api/legal-admin'
import { ApiError } from '@/api/errors'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { QueryState } from '@/components/query-state'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { Separator } from '@/components/ui/separator'
import { DataTableFrame } from '@/components/data-table'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { hasIdentitySession } from '@/stores/identity-session'
import { createEditor, DraftEditor, editorDirty } from './draft-editor'

const blankDraft: LegalDraftInput = {
  category: 'terms',
  position: 0,
  version: '',
  titles: { zh: '', en: '' },
  sections: [],
}

function documentEditor(doc: LegalDocument) {
  return createEditor(doc.slug, doc.draft?.revision ?? 0, {
    version: doc.draft?.version ?? '',
    titles: doc.draft?.titles ?? blankDraft.titles,
    sections: doc.draft?.sections ?? blankDraft.sections,
    category: doc.draft?.category ?? doc.category,
    position: doc.draft?.position ?? doc.position,
  })
}

export function LegalSettingsContent({ owner, publication, onPublication }: {
  owner: string
  publication?: string
  onPublication: (id?: string) => void
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`legalSettings.${key}`)
  const client = useQueryClient()
  const [view, setView] = useState('documents')
  const catalogQuery = useQuery({
    queryKey: ['legal-admin', owner, 'catalog'],
    queryFn: ({ signal }) => legalAdminApi.catalog(signal),
  })
  const job = useQuery({
    queryKey: ['legal-admin', owner, 'publication', publication],
    queryFn: ({ signal }) => {
      if (!publication) throw new Error('Missing publication ID')
      return legalAdminApi.publication(publication, signal)
    },
    enabled: !!publication,
    refetchInterval: ({ state }) =>
      state.data?.status === 'failed' || state.data?.status === 'published' ? false : 1500,
  })
  const status = job.data?.status
  useEffect(() => {
    if (status === 'published') {
      void client.invalidateQueries({ queryKey: ['legal-admin', owner, 'catalog'] })
      void client.invalidateQueries({ queryKey: ['legal'] })
      void client.invalidateQueries({ queryKey: ['registration-policy'] })
    }
  }, [client, owner, publication, status])
  const catalog = catalogQuery.data
  const documents = catalog?.items ?? []
  const publishing = !!publication && (!status || status === 'pending' || status === 'rendering')
  const { refetch } = catalogQuery
  const [editor, setEditor] = useState<ReturnType<typeof createEditor> | null>(null)
  const [nextEditor, setNextEditor] = useState<ReturnType<typeof createEditor> | 'reload' | null>(null)
  const [selected, setSelected] = useState<string[]>([])
  const [requirements, setRequirements] = useState<{ revision: number; slugs: string[] }>()
  const publishedRequirements = catalog?.required_slugs ?? []
  const required = requirements && requirements.revision === catalog?.revision
    ? requirements.slugs
    : publishedRequirements
  const [confirmation, setConfirmation] = useState<{ revision: number; key: string; body: Parameters<typeof legalAdminApi.publish>[2] }>()
  const changed = editorDirty(editor)
  const activeEditor = editor && (changed || editor.revision === 0 || documents.some((doc) =>
    doc.slug === editor.slug && doc.draft?.revision === editor.revision
  )) ? editor : null
  const requirementsChanged = JSON.stringify(required) !== JSON.stringify(publishedRequirements)
  const blocker = useBlocker({
    shouldBlockFn: ({ current, next }) =>
      hasIdentitySession() && (changed || requirementsChanged) &&
      (current.pathname !== next.pathname ||
        (next.routeId === '/_authenticated/general-settings' && next.search.tab !== 'legal')),
    enableBeforeUnload: changed || requirementsChanged,
    withResolver: true,
  })
  const save = useMutation({
    onError: undefined,
    mutationFn: (next: NonNullable<typeof editor>) => legalAdminApi.saveDraft(next.slug, next.revision, next.draft),
    onSuccess: async (result, next) => {
      const { revision, ...draft } = result
      setEditor(createEditor(next.slug, revision, draft))
      await refetch()
    },
  })
  const discard = useMutation({
    onError: undefined,
    mutationFn: (next: NonNullable<typeof editor>) => legalAdminApi.discardDraft(next.slug, next.revision),
    onSuccess: async () => {
      setEditor(null)
      await refetch()
    },
  })
  const publish = useMutation({
    onError: undefined,
    mutationFn: (command: NonNullable<typeof confirmation>) =>
      legalAdminApi.publish(command.revision, command.key, command.body),
    onSuccess: (job) => {
      setConfirmation(undefined)
      setSelected([])
      setRequirements(undefined)
      onPublication(job.id)
    },
  })
  const busy = save.isPending || discard.isPending || publish.isPending
  const drafts = documents.flatMap(({ slug, draft }) =>
    selected.includes(slug) && draft ? [{ slug, revision: draft.revision }] : []
  )
  const eligible = documents.filter((doc) =>
    doc.current_release_id || (doc.draft && selected.includes(doc.slug))
  )
  const canPublish = !!catalog && !changed && !busy && !publishing &&
    (drafts.length > 0 || requirementsChanged) &&
    required.every((slug) => eligible.some((doc) => doc.slug === slug))
  const error = save.error ?? discard.error
  const draftConflict = error instanceof ApiError && error.status === 409 ? error : undefined
  const publishConflict = publish.error instanceof ApiError && publish.error.status === 409
  function showEditor(next: ReturnType<typeof createEditor>) {
    if (changed) setNextEditor(next)
    else {
      save.reset()
      discard.reset()
      setEditor(next)
    }
  }
  function editDocument(doc: LegalDocument) {
    if (activeEditor?.slug === doc.slug) return
    showEditor(documentEditor(doc))
  }
  function toggleDraft(slug: string, checked: boolean) {
    setSelected((old) => checked ? [...old, slug] : old.filter((item) => item !== slug))
    if (!checked && !documents.find((doc) => doc.slug === slug)?.current_release_id) {
      changeRequired(required.filter((item) => item !== slug))
    }
  }
  function changeRequired(slugs: string[]) {
    if (catalog) setRequirements({ revision: catalog.revision, slugs })
  }
  function moveRequired(index: number, delta: number) {
    const reordered = [...required]
    const [slug] = reordered.splice(index, 1)
    reordered.splice(index + delta, 0, slug)
    changeRequired(reordered)
  }
  const newDocument = () => showEditor(createEditor('', 0, blankDraft))
  async function reloadDraft(discardConfirmed = false) {
    if (draftConflict && changed && !discardConfirmed) {
      setNextEditor('reload')
      return
    }
    const result = await refetch()
    if (!result.isSuccess) return
    if (draftConflict) {
      const doc = result.data.items.find(({ slug }) => slug === activeEditor?.slug)
      setEditor((current) => current === activeEditor ? (doc ? documentEditor(doc) : null) : current)
    }
    save.reset()
    discard.reset()
  }
  return (
    <Tabs value={view} onValueChange={setView} className='min-w-0 gap-4'>
      <div className='flex flex-wrap items-center justify-between gap-3'>
        <TabsList aria-label={tr('title')}>
          <TabsTrigger value='documents'>{tr('documents')}</TabsTrigger>
          <TabsTrigger value='acceptances'>{tr('acceptances')}</TabsTrigger>
        </TabsList>
        <div className='flex flex-wrap items-center gap-2'>
          <Button asChild variant='outline' size='sm'>
            <Link to='/legal'><ExternalLink aria-hidden='true' />{tr('openReader')}</Link>
          </Button>
          {view === 'documents' && (
            <Button variant='outline' size='sm' disabled={!catalog || busy} onClick={newDocument}>
              <Plus aria-hidden='true' />{tr('newDocument')}
            </Button>
          )}
          <Button size='sm' disabled={!canPublish} onClick={() => {
            if (!catalog) return
            publish.reset()
            setConfirmation({ revision: catalog.revision, key: crypto.randomUUID(), body: { drafts, required_slugs: required } })
          }}>
            <Send aria-hidden='true' />{tr('publish')}
            {drafts.length > 0 && <Badge variant='secondary'>{drafts.length}</Badge>}
          </Button>
        </div>
      </div>
      <Separator />
      {publication && (
        <div className='flex flex-wrap items-center gap-2 rounded-md border bg-muted/30 px-3 py-2' aria-live='polite'>
          <Badge variant='outline'>{tr(`publicationStatus.${status ?? 'pending'}`)}</Badge>
          {job.error && <QueryState error={job.error} retry={job.refetch} />}
          {job.data?.error && (
            <RequestErrorToast message={t(`legalSettings.publicationErrors.${job.data.error}`, { defaultValue: tr('publicationErrors.default') })} />
          )}
          {(job.error || status === 'failed' || status === 'published') && (
            <Button className='ms-auto' size='sm' variant='ghost' onClick={() => onPublication(undefined)}>{tr('closeStatus')}</Button>
          )}
        </div>
      )}
      <TabsContent value='documents' forceMount className='min-w-0 data-[state=inactive]:hidden'>
        {!catalog ? (
          <QueryState error={catalogQuery.error} retry={refetch} busy={catalogQuery.isFetching} />
        ) : (
          <div className='grid items-start gap-4 xl:grid-cols-[20rem_minmax(0,1fr)]'>
            <div className='min-w-0 space-y-4'>
              <section className='rounded-lg border'>
                <h2 className='border-b px-3 py-2 text-sm font-semibold'>{tr('documents')}</h2>
                {documents.length === 0 && <div className='px-3 py-2 text-sm text-muted-foreground'>{tr('empty')}</div>}
                <ul className='divide-y'>
                  {documents.map((doc) => {
                    const active = activeEditor?.slug === doc.slug
                    const title = doc.draft?.titles[i18n.language.startsWith('zh') ? 'zh' : 'en']
                    return (
                      <li key={doc.slug} data-active={active} className='flex items-center gap-1 px-2 data-[active=true]:bg-accent'>
                        {doc.draft && (
                          <Checkbox checked={selected.includes(doc.slug)} disabled={busy || publishing}
                            aria-label={`${tr('includeDraft')}: ${doc.slug}`}
                            onCheckedChange={(checked) => toggleDraft(doc.slug, checked === true)} />
                        )}
                        <button type='button' disabled={busy} aria-pressed={active} onClick={() => editDocument(doc)}
                          className='min-w-0 flex-1 space-y-1 rounded-md px-2 py-2 text-start hover:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring'>
                          <span className='block truncate text-sm font-medium' title={title || doc.slug}>{title || doc.slug}</span>
                          {title && <span className='block truncate font-mono text-xs text-muted-foreground'>{doc.slug}</span>}
                          <span className='flex flex-wrap gap-1'>
                            {doc.current_version && <Badge variant='outline'>{doc.current_version}</Badge>}
                            {doc.draft && <Badge variant='secondary'>{t('legalSettings.draftVersion', { version: doc.draft.version })}</Badge>}
                          </span>
                        </button>
                        {doc.current_release_id && (
                          <Button asChild size='icon-sm' variant='ghost'>
                            <Link to='/legal/$slug' params={{ slug: doc.slug }} title={tr('openReader')}
                              aria-label={`${tr('openReader')}: ${doc.slug}`}><ExternalLink /></Link>
                          </Button>
                        )}
                      </li>
                    )
                  })}
                </ul>
              </section>
              <section className='rounded-lg border'>
                <h2 className='border-b px-3 py-2 text-sm font-semibold'>{tr('consent')}</h2>
                <ul className='divide-y'>
                  {[...required, ...eligible.map(({ slug }) => slug).filter((slug) => !required.includes(slug))].map((slug, index) => {
                    const checked = index < required.length
                    return (
                      <li key={slug} className='flex min-h-10 items-center gap-2 px-2 py-1'>
                        <Checkbox checked={checked} disabled={busy || publishing} aria-label={`${tr('consent')}: ${slug}`}
                          onCheckedChange={(value) => changeRequired(value === true
                            ? [...required, slug] : required.filter((item) => item !== slug))} />
                        <span className='min-w-0 flex-1 wrap-anywhere text-sm'>{slug}</span>
                        {checked && (
                          <div className='flex shrink-0'>
                            <Button size='icon-sm' variant='ghost' disabled={busy || publishing || index === 0}
                              title={tr('moveUp')} aria-label={`${tr('moveUp')}: ${slug}`}
                              onClick={() => moveRequired(index, -1)}><ArrowUp /></Button>
                            <Button size='icon-sm' variant='ghost' disabled={busy || publishing || index === required.length - 1}
                              title={tr('moveDown')} aria-label={`${tr('moveDown')}: ${slug}`}
                              onClick={() => moveRequired(index, 1)}><ArrowDown /></Button>
                          </div>
                        )}
                      </li>
                    )
                  })}
                </ul>
              </section>
            </div>
            <div className='min-w-0 space-y-3'>
              {draftConflict ? (
                <RequestErrorToast message={draftConflict.message} retry={reloadDraft}
                  retryLabel={tr('reloadCatalog')} busy={catalogQuery.isFetching} />
              ) : error && <QueryState error={error} retry={reloadDraft} busy={catalogQuery.isFetching} />}
              {activeEditor ? (
                <DraftEditor key={`${activeEditor.canRename ? 'new' : activeEditor.slug}:${activeEditor.revision}`}
                  editor={activeEditor} dirty={changed} busy={busy} onChange={setEditor}
                  onSave={() => { discard.reset(); save.mutate(activeEditor) }}
                  onDiscard={() => { save.reset(); discard.mutate(activeEditor) }} />
              ) : (
                <div className='flex flex-col items-center gap-3 rounded-lg border border-dashed px-4 py-12'>
                  <FileText aria-hidden='true' className='size-8 text-muted-foreground' />
                  <Button disabled={busy} onClick={newDocument}><Plus aria-hidden='true' />{tr('newDocument')}</Button>
                </div>
              )}
            </div>
          </div>
        )}
      </TabsContent>
      <TabsContent value='acceptances'>
        {view === 'acceptances' && <Acceptances owner={owner} />}
      </TabsContent>
      <ConfirmDialog open={!!confirmation} onOpenChange={(open) => { if (!open && !publish.isPending) setConfirmation(undefined) }}
        title={t('legalSettings.publish')} desc={t('legalSettings.publishConfirm')}
        confirmText={t(publishConflict ? 'legalSettings.reloadCatalog' : 'legalSettings.publish')}
        isLoading={publish.isPending}
        handleConfirm={() => {
          if (publishConflict) {
            setConfirmation(undefined)
            void refetch()
          } else if (confirmation) publish.mutate(confirmation)
        }}>
        {confirmation && (
          <div className='space-y-2 text-sm'>
            <ul className='space-y-1'>
              {confirmation.body.drafts.map(({ slug }) => {
                const doc = documents.find((item) => item.slug === slug)
                return <li key={slug}>{slug} · {doc?.current_version ?? '—'} → {doc?.draft?.version}</li>
              })}
            </ul>
            <p>{confirmation.body.required_slugs.length
              ? t('legalSettings.requiredList', { documents: confirmation.body.required_slugs.join(', ') })
              : t('legalSettings.noRequirements')}</p>
            {publishConflict
              ? <RequestErrorToast message={t('legalSettings.publicationErrors.publication_conflict')} />
              : publish.error && <QueryState error={publish.error} />}
          </div>
        )}
      </ConfirmDialog>
      <ConfirmDialog open={blocker.status === 'blocked' || !!nextEditor} onOpenChange={(open) => {
        if (!open) { blocker.reset?.(); setNextEditor(null) }
      }} title={t('generalSettings.discard')} desc={t('legalSettings.unsaved')}
        confirmText={t('generalSettings.discardAction')} handleConfirm={() => {
          if (blocker.status === 'blocked') blocker.proceed()
          else if (nextEditor === 'reload') {
            setNextEditor(null)
            void reloadDraft(true)
          } else if (nextEditor) {
            save.reset()
            discard.reset()
            setEditor(nextEditor)
            setNextEditor(null)
          }
        }} />
    </Tabs>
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
