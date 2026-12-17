import { RequestErrorToast } from '@/components/request-error-toast'
import { useEffect, useState } from 'react'
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useBlocker } from '@tanstack/react-router'
import { ArrowDown, ArrowUp, FileText, Plus } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { legalAdminApi, type LegalCatalog, type LegalDocument, type LegalDraftInput } from '@/api/legal-admin'
import { ApiError } from '@/api/errors'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { GeneralSettings } from '../general-settings'
import { QueryState } from '@/components/query-state'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { allows, hasIdentitySession, useIdentitySession } from '@/stores/identity-session'
import { createEditor, DraftEditor, editorDirty } from './draft-editor'

const blankDraft: LegalDraftInput = {
  category: 'terms',
  position: 0,
  version: '',
  titles: { zh: '', en: '' },
  sections: [],
}

type Props = {
  publication?: string
  onPublication: (id?: string) => void
}

export function LegalSettings(props: Props) {
  const { t } = useTranslation()
  const owner = useIdentitySession((state) => state.session?.id)
  const allowed = useIdentitySession(() => allows('security.settings.manage'))
  return (
    <GeneralSettings legal={
      allowed && owner
        ? <LegalSettingsContent key={owner} owner={owner} {...props} />
        : <RequestErrorToast persistent message={t('generalSettings.forbidden')} />
    } />
  )
}

function LegalSettingsContent({ owner, publication, onPublication }: Props & { owner: string }) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const [view, setView] = useState<'documents' | 'acceptances'>('documents')
  const catalogKey = ['legal-admin', owner, 'catalog']
  const catalog = useQuery({
    queryKey: catalogKey,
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
  const choice = catalog.data && (
    <CatalogEditor
      catalog={catalog.data}
      publishing={!!publication && (!status || status === 'pending' || status === 'rendering')}
      hidden={view !== 'documents'}
      onRefresh={catalog.refetch}
      onPublication={onPublication}
    />
  )
  return (
    <div className='space-y-5'>
      <div className='flex flex-wrap items-center justify-between gap-3 border-b pb-4'>
        <div className='flex items-center rounded-lg bg-muted p-1'>
        {(['documents', 'acceptances'] as const).map((tab) => (
          <Button key={tab} size='sm' variant={tab === view ? 'default' : 'ghost'}
            aria-pressed={tab === view} onClick={() => setView(tab)}>
            {t(`legalSettings.${tab}`)}
          </Button>
        ))}
        </div>
        <Button asChild variant='outline' size='sm'><Link to='/legal'>{t('legalSettings.openReader')}</Link></Button>
      </div>
      {publication && (
        <section className='flex flex-wrap items-center gap-3 rounded-lg border p-3' aria-live='polite'>
          <p>{t(`legalSettings.publicationStatus.${status ?? 'pending'}`)}</p>
          {job.error && <QueryState error={job.error} retry={job.refetch} />}
          {job.data?.error && (
            <RequestErrorToast message={t(`legalSettings.publicationErrors.${job.data.error}`, { defaultValue: t('legalSettings.publicationErrors.default') })} />
          )}
          {(job.error || status === 'failed' || status === 'published') && (
            <Button size='sm' variant='outline' onClick={() => onPublication(undefined)}>{t('legalSettings.closeStatus')}</Button>
          )}
        </section>
      )}
      {view === 'documents' && !catalog.data &&
        <QueryState error={catalog.error} retry={catalog.refetch} busy={catalog.isFetching} />}
      {choice}
      {view === 'acceptances' && <Acceptances owner={owner} />}
    </div>
  )
}

function CatalogEditor({
  catalog, hidden, onRefresh, onPublication, publishing,
}: {
  catalog: LegalCatalog
  hidden: boolean
  onRefresh: () => Promise<unknown>
  onPublication: Props['onPublication']
  publishing: boolean
}) {
  const { t } = useTranslation()
  const [editor, setEditor] = useState<ReturnType<typeof createEditor> | null>(null)
  const [nextEditor, setNextEditor] = useState<ReturnType<typeof createEditor> | null>(null)
  const [selected, setSelected] = useState<string[]>([])
  const [requirements, setRequirements] = useState<{ revision: number; slugs: string[] }>()
  const required = requirements?.revision === catalog.revision ? requirements.slugs : catalog.required_slugs
  const [confirmation, setConfirmation] = useState<{ revision: number; key: string; body: Parameters<typeof legalAdminApi.publish>[2] }>()
  const changed = editorDirty(editor)
  const activeEditor = editor && (changed || editor.revision === 0 || catalog.items.some((doc) =>
    doc.slug === editor.slug && doc.draft?.revision === editor.revision
  )) ? editor : null
  const requirementsChanged = JSON.stringify(required) !== JSON.stringify(catalog.required_slugs)
  const blocker = useBlocker({
    shouldBlockFn: ({ current, next }) =>
      hasIdentitySession() && current.pathname !== next.pathname && (changed || requirementsChanged),
    enableBeforeUnload: changed || requirementsChanged,
    withResolver: true,
  })
  const save = useMutation({
    onError: undefined,
    mutationFn: (next: NonNullable<typeof editor>) => legalAdminApi.saveDraft(next.slug, next.revision, next.draft),
    onSuccess: async (result, next) => {
      const { revision, ...draft } = result
      setEditor(createEditor(next.slug, revision, draft))
      await onRefresh()
    },
  })
  const discard = useMutation({
    onError: undefined,
    mutationFn: (next: NonNullable<typeof editor>) => legalAdminApi.discardDraft(next.slug, next.revision),
    onSuccess: async () => {
      setEditor(null)
      await onRefresh()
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
  const drafts = catalog.items.flatMap(({ slug, draft }) =>
    selected.includes(slug) && draft ? [{ slug, revision: draft.revision }] : []
  )
  const eligible = catalog.items.filter((doc) =>
    doc.current_release_id || (doc.draft && selected.includes(doc.slug))
  )
  const canPublish = !changed && !busy && !publishing &&
    (drafts.length > 0 || requirementsChanged) &&
    required.every((slug) => eligible.some((doc) => doc.slug === slug))
  const error = save.error ?? discard.error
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
    const revision = doc.draft?.revision ?? 0
    if (editor?.slug === doc.slug && editor.revision === revision) return
    showEditor(createEditor(doc.slug, revision, {
      version: doc.draft?.version ?? '',
      titles: doc.draft?.titles ?? blankDraft.titles,
      sections: doc.draft?.sections ?? blankDraft.sections,
      category: doc.draft?.category ?? doc.category,
      position: doc.draft?.position ?? doc.position,
    }))
  }
  function toggleDraft(slug: string, checked: boolean) {
    setSelected((old) => checked ? [...old, slug] : old.filter((item) => item !== slug))
    if (!checked && !catalog.items.find((doc) => doc.slug === slug)?.current_release_id) {
      setRequirements({ revision: catalog.revision, slugs: required.filter((item) => item !== slug) })
    }
  }
  function changeRequired(slugs: string[]) {
    setRequirements({ revision: catalog.revision, slugs })
  }
  function moveRequired(index: number, delta: number) {
    const reordered = [...required]
    const [slug] = reordered.splice(index, 1)
    reordered.splice(index + delta, 0, slug)
    changeRequired(reordered)
  }
  return (
    <div hidden={hidden} className={hidden ? 'hidden' : 'grid items-start gap-5 xl:grid-cols-[minmax(18rem,1fr)_minmax(0,1.55fr)]'}>
      <div className='min-w-0 space-y-5'>
        <section className='space-y-3 rounded-xl border bg-card p-5 shadow-xs'>
          <div className='flex flex-wrap items-center justify-between gap-2'>
            <h2 className='text-base font-semibold'>{t('legalSettings.documents')}</h2>
            <Button size='sm' variant='outline' disabled={busy} onClick={() => showEditor(createEditor('', 0, blankDraft))}>
              <Plus aria-hidden='true' />{t('legalSettings.newDocument')}
            </Button>
          </div>
          {!catalog.items.length && <p className='text-sm text-muted-foreground'>{t('legalSettings.empty')}</p>}
          <ul className='divide-y'>
            {catalog.items.map((doc) => (
              <li key={doc.slug} className='space-y-2 py-3'>
                <div className='flex flex-wrap items-center justify-between gap-2'>
                  <div className='min-w-0'>
                    <p className='flex items-center gap-2 text-sm font-semibold break-all'>
                      <FileText className='size-4 shrink-0 text-muted-foreground' />{doc.slug}
                    </p>
                    <p className='text-sm text-muted-foreground'>
                      {doc.current_version
                        ? t('legalSettings.currentVersion', { version: doc.current_version })
                        : t('legalSettings.unpublished')}
                      {doc.draft && ` · ${t('legalSettings.draftVersion', { version: doc.draft.version })}`}
                    </p>
                  </div>
                  <Button size='sm' variant='outline' disabled={busy} onClick={() => editDocument(doc)}>
                    {t('legalSettings.edit')}
                  </Button>
                </div>
                {doc.draft && (
                  <label className='flex items-center gap-2 text-sm'>
                    <Checkbox checked={selected.includes(doc.slug)} disabled={busy || publishing}
                      onCheckedChange={(checked) => toggleDraft(doc.slug, checked === true)} />
                    {t('legalSettings.includeDraft')}
                  </label>
                )}
                {doc.current_release_id && (
                  <Link className='text-sm text-primary underline' to='/legal/$slug' params={{ slug: doc.slug }}>
                    {t('legalSettings.openReader')}
                  </Link>
                )}
              </li>
            ))}
          </ul>
        </section>
        <section className='space-y-3 rounded-xl border bg-card p-5 shadow-xs'>
          <h2 className='text-base font-semibold'>{t('legalSettings.consent')}</h2>
          <p className='text-sm text-muted-foreground'>{t('legalSettings.consentHint')}</p>
          <fieldset disabled={busy || publishing} className='space-y-3'>
            {eligible.map((doc) => (
              <label key={doc.slug} className='flex items-center gap-2 text-sm'>
                <Checkbox checked={required.includes(doc.slug)}
                  onCheckedChange={(checked) => changeRequired(checked === true
                    ? [...required, doc.slug] : required.filter((slug) => slug !== doc.slug))} />
                <span className='break-all'>{doc.slug}</span>
              </label>
            ))}
            {required.length > 0 && (
              <ol className='space-y-1 rounded-lg bg-muted/50 p-2'>
                {required.map((slug, index) => (
                  <li key={slug} className='flex min-w-0 items-center gap-1 ps-2 text-sm'>
                    <span className='min-w-0 flex-1 break-all'>{index + 1}. {slug}</span>
                    <Button size='icon' variant='ghost' disabled={!index} aria-label={t('legalSettings.moveUp')}
                      onClick={() => moveRequired(index, -1)}><ArrowUp /></Button>
                    <Button size='icon' variant='ghost' disabled={index === required.length - 1} aria-label={t('legalSettings.moveDown')}
                      onClick={() => moveRequired(index, 1)}><ArrowDown /></Button>
                  </li>
                ))}
              </ol>
            )}
          </fieldset>
          <Button className='w-full' disabled={!canPublish} onClick={() => {
            publish.reset()
            setConfirmation({ revision: catalog.revision, key: crypto.randomUUID(), body: { drafts, required_slugs: required } })
          }}>{t('legalSettings.publish')}</Button>
        </section>
      </div>
      <div className='min-w-0 space-y-3'>
        {error && <QueryState error={error} retry={() => {
          save.reset()
          discard.reset()
          void onRefresh()
        }} />}
        {!activeEditor && (
          <div className='flex flex-col items-center gap-3 rounded-xl border border-dashed bg-muted/20 px-6 py-12 text-center'>
            <FileText className='size-8 text-muted-foreground' />
            <h2 className='font-semibold'>{t('legalSettings.title')}</h2>
            <p className='text-sm text-muted-foreground'>{t('legalSettings.editorHint')}</p>
            <Button disabled={busy} onClick={() => showEditor(createEditor('', 0, blankDraft))}>
              <Plus />{t('legalSettings.newDocument')}
            </Button>
          </div>
        )}
        {activeEditor && <DraftEditor key={`${activeEditor.canRename ? 'new' : activeEditor.slug}:${activeEditor.revision}`}
          editor={activeEditor} dirty={changed} busy={busy} onChange={setEditor}
          onSave={() => { discard.reset(); save.mutate(activeEditor) }}
          onDiscard={() => { save.reset(); discard.mutate(activeEditor) }} />}
      </div>
      <ConfirmDialog open={!!confirmation} onOpenChange={(open) => { if (!open && !publish.isPending) setConfirmation(undefined) }}
        title={t('legalSettings.publish')} desc={t('legalSettings.publishConfirm')}
        confirmText={t(publishConflict ? 'legalSettings.reloadCatalog' : 'legalSettings.publish')}
        isLoading={publish.isPending}
        handleConfirm={() => {
          if (publishConflict) {
            setConfirmation(undefined)
            void onRefresh()
          } else if (confirmation) publish.mutate(confirmation)
        }}>
        {confirmation && (
          <div className='space-y-2 text-sm'>
            <ul className='space-y-1'>
              {confirmation.body.drafts.map(({ slug }) => {
                const doc = catalog.items.find((item) => item.slug === slug)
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
          else if (nextEditor) {
            save.reset()
            discard.reset()
            setEditor(nextEditor)
            setNextEditor(null)
          }
        }} />
    </div>
  )
}

function Acceptances({ owner }: { owner: string }) {
  const { t, i18n } = useTranslation()
  const query = useInfiniteQuery({
    queryKey: ['legal-admin', owner, 'acceptances'],
    queryFn: ({ pageParam, signal }) => legalAdminApi.acceptances(pageParam, signal),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page) => page.next_cursor ?? undefined,
  })
  if (!query.data) return <QueryState error={query.error} retry={query.refetch} busy={query.isFetching} />
  const items = query.data.pages.flatMap((page) => page.items)
  const time = new Intl.DateTimeFormat(i18n.language, { dateStyle: 'medium', timeStyle: 'short' })
  return (
    <section className='space-y-3 rounded-xl border bg-card p-5 shadow-xs'>
      <h2 className='text-base font-semibold'>{t('legalSettings.acceptances')}</h2>
      {items.length === 0 && <p className='text-muted-foreground'>{t('legalSettings.noAcceptances')}</p>}
      <ul className='divide-y'>
        {items.map((record) => (
          <li key={record.id} className='space-y-1 py-3 text-sm break-all'>
            <p><time dateTime={record.accepted_at}>{time.format(new Date(record.accepted_at))}</time>
              {' · '}{t(`legalSettings.events.${record.event}`, { defaultValue: record.event })}
              {record.locale && (record.locale === 'zh' ? ' · 简体中文' : ' · English')}</p>
            <p>{t('legalSettings.userId', { id: record.user_id })}</p>
            <p>{record.set_id
              ? t('legalSettings.setId', { id: record.set_id })
              : t('legalSettings.legacyRevision', { revision: record.legacy_revision })}</p>
          </li>
        ))}
      </ul>
      {query.error && <QueryState error={query.error} retry={query.fetchNextPage} />}
      {query.hasNextPage && <Button variant='outline' disabled={query.isFetchingNextPage}
        onClick={() => void query.fetchNextPage()}>{t('legalSettings.loadMore')}</Button>}
    </section>
  )
}
