import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  type ColumnDef,
  getCoreRowModel,
  getFilteredRowModel,
  getPaginationRowModel,
  getSortedRowModel,
  useReactTable,
} from '@tanstack/react-table'
import {
  Download,
  Pencil,
  Plus,
  RefreshCw,
  RotateCcw,
  Trash2,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { procurementPricingApi } from '@/api/procurement-pricing'
import { allows, useIdentitySession } from '@/stores/identity-session'
import {
  pricingProviderLabel,
  pricingProviderOptions,
} from '@/lib/upstream-platforms'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { TableViewport } from '@/components/data-table/viewport'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Separator } from '@/components/ui/separator'
import { DataTableRows } from '@/components/data-table/rows'
import { ConfigurationSection } from '@/components/configuration-section'
import {
  DataTableColumnHeader,
  DataTablePagination,
  DataTableToolbar,
} from '@/components/data-table'
import { RequestErrorToast } from '@/components/request-error-toast'
import { UpstreamPlatformSelect } from '@/components/upstream-platform-select'
import {
  emptyPrices,
  newPricingEntry,
  normalizedPrice,
  operationPriceFields,
  priceFields,
  pricingErrors,
  pricingRows,
  priceEditorEntry,
  type PricingEntry,
  type PricingRow,
} from './pricing-draft'
import { PricingSyncDialog } from './pricing-sync-dialog'

function PriceEditor({
  entry,
  entries,
  providers,
  pending,
  available,
  onApply,
  onClose,
  onRestoreFocus,
}: {
  entry: PricingEntry
  entries: PricingRow[]
  providers: string[]
  pending: boolean
  available: boolean
  onApply: (entry: PricingEntry, action: 'replace' | 'multiplier') => Promise<void>
  onClose: () => void
  onRestoreFocus: () => void
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t('modelPricing.' + key)
  const [draft, setDraft] = useState(() => structuredClone(entry))
  const [multiplier, setMultiplier] = useState(() => String(entry.multiplierBps / 10_000))
  const [errors, setErrors] = useState<Record<string, string>>({})
  const formRef = useRef<HTMLFormElement>(null)
  const id = useId()
  const existing = entries.some((item) => item.id === entry.id)
  const dirty =
    multiplier !== String(entry.multiplierBps / 10_000) ||
    JSON.stringify(draft) !== JSON.stringify(entry)
  const patch = (next: Partial<PricingEntry>) => {
    setDraft((current) => ({ ...current, ...next }))
    setErrors({})
  }
  async function apply() {
    if (pending || !available) return
    const knownModel = entries.some(
      (item) =>
        item.provider === draft.provider &&
        item.model === draft.model &&
        item.knownModel
    )
    const multiplierBps = /^\d+(?:\.\d{0,4})?$/.test(multiplier.trim())
      ? Math.round(Number(multiplier) * 10_000)
      : NaN
    const next = { ...draft, multiplierBps }
    const issues = pricingErrors(next, knownModel)
    if (!providers.includes(draft.provider)) issues.provider = 'providerError'
    if (
      !existing &&
      entries.some(
        (item) =>
          item.id !== entry.id &&
          item.provider === draft.provider &&
          item.model === draft.model
      )
    ) {
      issues.model = 'duplicateError'
    }
    if (Object.keys(issues).length) {
      setErrors(issues)
      toast.error(t('procurementPricing.' + Object.values(issues)[0]), {
        id: 'model-pricing-validation',
      })
      requestAnimationFrame(() =>
        formRef.current
          ?.querySelector<HTMLElement>('[aria-invalid="true"]')
          ?.focus()
      )
      return
    }
    const multiplierOnly = existing && next.multiplierBps !== entry.multiplierBps &&
      JSON.stringify(normalizedPrice(draft)) === JSON.stringify(normalizedPrice(entry))
    await onApply(next, multiplierOnly ? 'multiplier' : 'replace')
  }
  const field = (
    path: string,
    label: string,
    value: string,
    onChange: (value: string) => void,
    money = false
  ) => (
    <div className='min-w-0 space-y-2' key={path}>
      <Label htmlFor={id + path}>{label}</Label>
      <Input
        id={id + path}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        inputMode={money ? 'decimal' : 'text'}
        maxLength={money ? 21 : 160}
        spellCheck={false}
        autoComplete='off'
        disabled={pending || (existing && path === 'model')}
        aria-invalid={!!errors[path]}
        aria-describedby={errors[path] ? id + path + '-error' : undefined}
      />
      {errors[path] && (
        <span id={id + path + '-error'} className='text-xs text-destructive'>
          {t('procurementPricing.' + errors[path])}
        </span>
      )}
    </div>
  )
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (open) return
        if (pending) return
        if (dirty)
          toast.warning(tr('unsavedEditor'), { id: 'model-pricing-dirty' })
        else onClose()
      }}
    >
      <DialogContent
        className='max-h-[85dvh] overflow-y-auto overscroll-contain sm:max-w-xl'
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          onRestoreFocus()
        }}
      >
        <DialogHeader>
          <DialogTitle>
            {tr(entries.some((item) => item.id === entry.id) ? 'edit' : 'add')}
          </DialogTitle>
          <DialogDescription className='sr-only'>
            {tr('catalog')}
          </DialogDescription>
        </DialogHeader>
        <form
          ref={formRef}
          noValidate
          className='space-y-4'
          onSubmit={(event) => {
            event.preventDefault()
            void apply()
          }}
        >
          <div className='grid gap-4 sm:grid-cols-2'>
            <div className='space-y-2'>
              <Label htmlFor={id + 'provider'}>{tr('provider')}</Label>
              <UpstreamPlatformSelect
                id={id + 'provider'}
                className='w-full'
                value={draft.provider}
                disabled={pending || existing}
                options={pricingProviderOptions(providers)}
                aria-invalid={!!errors.provider}
                aria-describedby={
                  errors.provider ? id + 'provider-error' : undefined
                }
                onValueChange={(provider) => {
                  patch({
                    provider,
                    bands: { standard: emptyPrices() },
                    searchCallUsd: undefined,
                    realtimeSessionUsd: undefined,
                  })
                }}
              />
              {errors.provider && (
                <span id={id + 'provider-error'} className='text-xs text-destructive'>
                  {t('procurementPricing.providerError')}
                </span>
              )}
            </div>
            {field('model', tr('model'), draft.model, (model) =>
              patch({ model })
            )}
          </div>
          <Separator />
          <div className='grid grid-cols-1 gap-4 sm:grid-cols-2'>
            {priceFields.map((key) =>
              field(
                'bands.standard.' + key,
                tr(key),
                draft.bands.standard?.[key] ?? '',
                (next) =>
                  patch({
                    bands: {
                      standard: {
                        ...(draft.bands.standard ?? emptyPrices()),
                        [key]: next,
                      },
                    },
                  }),
                true
              )
            )}
          </div>
          {field('multiplierBps', t('procurementPricing.multiplier'), multiplier, (value) => {
            setMultiplier(value)
            setErrors({})
          }, true)}
          {draft.provider === 'openai' && (
            <div className='space-y-3'>
              <div className='grid grid-cols-1 gap-4 sm:grid-cols-2'>
                {operationPriceFields.map((key) =>
                  field(
                    key,
                    t('procurementPricing.' + key),
                    draft[key] ?? '',
                    (value) => patch({ [key]: value === '' ? undefined : value }),
                    true
                  )
                )}
              </div>
            </div>
          )}
          <DialogFooter>
            <Button
              type='button'
              variant='outline'
              disabled={pending}
              onClick={onClose}
            >
              {t('common.cancel')}
            </Button>
            <Button type='submit' disabled={pending || !available}>
              {t('gatewayModels:save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

export function PricingSettings({
  onDirtyChange,
  onPendingChange,
  onWritten,
}: {
  onDirtyChange: (dirty: boolean) => void
  onPendingChange: (pending: boolean) => void
  onWritten: () => Promise<void>
}) {
  const { t } = useTranslation()
  const tr = useCallback((key: string) => t('modelPricing.' + key), [t])
  const sessionId = useIdentitySession((state) => state.session?.id)
  const canManage = useIdentitySession(
    (state) =>
      state.session?.audience === 'management' &&
      allows('security.settings.manage')
  )
  const query = useQuery({
    queryKey: ['procurement-pricing', sessionId],
    queryFn: ({ signal }) => procurementPricingApi.load(signal),
    enabled: canManage,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  })
  const entries = useMemo(
    () => (query.data ? pricingRows(query.data) : []),
    [query.data]
  )
  const providers = useMemo(
    () =>
      pricingProviderOptions(Object.keys(query.data?.defaults ?? {})).map(
        ({ value }) => value
      ),
    [query.data]
  )
  const [pending, setPending] = useState(false)
  const [syncOpen, setSyncOpen] = useState(false)
  const [editor, setEditor] = useState<PricingEntry | null>(null)
  const [removing, setRemoving] = useState<PricingRow | null>(null)
  const [removalAction, setRemovalAction] = useState<'reset' | 'delete'>(
    'delete'
  )
  const trigger = useRef<HTMLElement | null>(null)
  const addRef = useRef<HTMLButtonElement>(null)
  const scrollRef = useRef<HTMLDivElement>(null)
  const unavailable = !canManage || query.isPending || query.isError || pending
  useEffect(() => {
    onDirtyChange(!!editor || syncOpen || pending)
    onPendingChange(pending)
  }, [editor, syncOpen, pending, onDirtyChange, onPendingChange])
  useEffect(
    () => () => {
      onDirtyChange(false)
      onPendingChange(false)
    },
    [onDirtyChange, onPendingChange]
  )
  async function write(
    entry: PricingEntry,
    action: 'replace' | 'multiplier' | 'reset' | 'delete'
  ) {
    if (unavailable || query.isFetching) return
    setPending(true)
    try {
      const result =
        action === 'delete'
          ? await procurementPricingApi.remove(entry.provider, entry.model)
          : action === 'reset'
            ? await procurementPricingApi.reset(entry.provider, entry.model)
            : action === 'multiplier'
              ? await procurementPricingApi.setMultiplier(entry.provider, entry.model, entry.multiplierBps)
              : await procurementPricingApi.replace(entry.provider, entry.model, normalizedPrice(entry))
      if (!result.saved) throw new Error(t('gatewayModels:saveFailed'))
      setEditor(null)
      setRemoving(null)
      toast.success(
        t(
          'gatewayModels:' +
            (action === 'delete'
              ? 'deleted'
              : action === 'reset'
                ? 'resetSaved'
                : 'saved')
        )
      )
      await onWritten()
      const refreshed = await query.refetch()
      if (refreshed.isError)
        toast.warning(t('procurementPricing.savedRefreshFailed'), {
          id: 'procurement-pricing-refresh',
        })
    } catch (error) {
      toast.error(
        error instanceof Error ? error.message : t('gatewayModels:saveFailed'),
        {
          id: 'procurement-pricing-save',
        }
      )
    } finally {
      setPending(false)
    }
  }
  function restoreFocus() {
    if (trigger.current?.isConnected) trigger.current.focus()
    else addRef.current?.focus()
  }
  const columns = useMemo<ColumnDef<PricingRow>[]>(
    () => [
      {
        accessorKey: 'model',
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={tr('model')} />
        ),
        enableHiding: false,
        cell: ({ row }) => (
          <span
            className='block max-w-52 truncate font-medium'
            title={row.original.model}
          >
            {row.original.model}
          </span>
        ),
      },
      {
        accessorKey: 'provider',
        header: tr('provider'),
        cell: ({ row }) => pricingProviderLabel(row.original.provider),
        filterFn: (row, id, values: string[]) =>
          values.includes(row.getValue(id)),
      },
      ...priceFields.map(
        (field): ColumnDef<PricingRow> => ({
          id: field,
          meta: { label: tr(field) },
          accessorFn: (entry) => entry.effective.bands.standard?.[field],
          sortingFn: (a, b) => {
            const left = a.original.effective.bands.standard?.[field]
            const right = b.original.effective.bands.standard?.[field]
            if (left === undefined || right === undefined)
              return left === right ? 0 : left === undefined ? 1 : -1
            const ticks = (value: string) => {
              const [whole, fraction = ''] = value.split('.')
              return BigInt(whole) * 10_000n + BigInt(fraction.padEnd(4, '0'))
            }
            const delta = ticks(left) - ticks(right)
            return delta === 0n ? 0 : delta > 0n ? 1 : -1
          },
          header: ({ column }) => (
            <DataTableColumnHeader
              column={column}
              title={tr(field)}
              className='justify-start'
            />
          ),
          cell: ({ row }) => (
            <span className='block text-left tabular-nums'>
              {row.original.effective.bands.standard?.[field] ?? '\u2014'}
            </span>
          ),
        })
      ),
      {
        id: 'multiplierBps',
        accessorFn: (row) => row.effective.multiplierBps,
        header: t('procurementPricing.multiplier'),
        cell: ({ row }) => t('procurementPricing.multiplierValue', {
          value: row.original.effective.multiplierBps / 10_000,
        }),
      },
      {
        id: 'searchCallUsd',
        accessorFn: (row) => row.effective.searchCallUsd,
        header: t('procurementPricing.searchCallShort'),
        cell: ({ row }) => row.original.effective.searchCallUsd ?? '\u2014',
      },
      {
        id: 'realtimeSessionUsd',
        accessorFn: (row) => row.effective.realtimeSessionUsd,
        header: t('procurementPricing.realtimeSessionShort'),
        cell: ({ row }) => (
          <span className='whitespace-nowrap tabular-nums'>
            {row.original.effective.realtimeSessionUsd ?? '\u2014'}
          </span>
        ),
      },
      {
        id: 'source',
        header: t('procurementPricing.source'),
        cell: ({ row }) => (
          <Badge variant='outline'>
            {t('procurementPricing.' + row.original.source)}
          </Badge>
        ),
      },
      {
        id: 'actions',
        meta: { rowActions: true },
        header: () => <span className='sr-only'>{t('common.actions')}</span>,
        enableHiding: false,
        cell: ({ row }) => (
          <div className='flex justify-end gap-0.5'>
            <Button
              type='button'
              size='icon'
              variant='ghost'
              className='size-8'
              aria-label={tr('editEntry') + ' ' + row.original.model}
              title={tr('editEntry') + ' ' + row.original.model}
              disabled={unavailable || query.isFetching}
              onClick={() => {
                trigger.current = document.activeElement as HTMLElement
                setEditor(priceEditorEntry(row.original))
              }}
            >
              <Pencil className='size-4' />
            </Button>
            <Button
              type='button'
              size='icon'
              variant='ghost'
              className='size-8'
              aria-label={
                t('procurementPricing.reset') + ' ' + row.original.model
              }
              title={t('procurementPricing.reset') + ' ' + row.original.model}
              disabled={
                unavailable ||
                query.isFetching ||
                row.original.source !== 'override'
              }
              onClick={() => {
                trigger.current = document.activeElement as HTMLElement
                setRemovalAction('reset')
                setRemoving(row.original)
              }}
            >
              <RotateCcw className='size-4' />
            </Button>
            <Button
              type='button'
              size='icon'
              variant='ghost'
              className='size-8'
              aria-label={t('gatewayModels:deleteNamed', {
                model: row.original.model,
              })}
              title={t('gatewayModels:deleteNamed', {
                model: row.original.model,
              })}
              disabled={unavailable || query.isFetching}
              onClick={() => {
                trigger.current = document.activeElement as HTMLElement
                setRemovalAction('delete')
                setRemoving(row.original)
              }}
            >
              <Trash2 className='size-4' />
            </Button>
          </div>
        ),
      },
    ],
    [tr, t, unavailable, query.isFetching]
  )
  // The table owns mutable state and is intentionally not compiler-memoized.
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: entries,
    columns,
    getRowId: (row) => row.id,
    getCoreRowModel: getCoreRowModel(),
    getFilteredRowModel: getFilteredRowModel(),
    getSortedRowModel: getSortedRowModel(),
    getPaginationRowModel: getPaginationRowModel(),
    globalFilterFn: (row, _id, query: string) =>
      row.original.model.toLowerCase().includes(query.trim().toLowerCase()),
  })
  const { pagination, sorting, columnFilters, globalFilter } = table.getState()
  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 })
  }, [
    pagination.pageIndex,
    pagination.pageSize,
    sorting,
    columnFilters,
    globalFilter,
  ])
  return (
    <ConfigurationSection
      id='model-pricing-catalog'
      title={t('gatewayModels:catalog')}
      className='min-h-0 flex-1'
      contentClassName='flex min-h-0 flex-1 flex-col gap-4 space-y-0'
    >
      <DataTableToolbar
        actions={
          <>
            <Button
              type='button'
              variant='outline'
              size='icon-sm'
              title={t('identity.refresh')}
              aria-label={t('identity.refresh')}
              disabled={!canManage || query.isFetching || pending || !!editor}
              onClick={() => void query.refetch()}
            >
              <RefreshCw className='size-4' />
            </Button>
            <Button
              type='button'
              variant='outline'
              size='icon-sm'
              title={t('gatewayModels:sync')}
              aria-label={t('gatewayModels:sync')}
              disabled={unavailable || query.isFetching || !!editor}
              onClick={() => setSyncOpen(true)}
            >
              <Download aria-hidden='true' className='size-4' />
            </Button>
            <Button
              ref={addRef}
              type='button'
              size='sm'
              disabled={unavailable || query.isFetching || !providers.length}
              onClick={() => {
                trigger.current = addRef.current
                setEditor(
                  newPricingEntry(
                    providers.includes('openai') ? 'openai' : providers[0]
                  )
                )
              }}
            >
              <Plus className='size-4' />
              {tr('add')}
            </Button>
          </>
        }
        table={table}
        searchPlaceholder={tr('search')}
        filters={[
          {
            columnId: 'provider',
            title: tr('provider'),
            options: pricingProviderOptions(providers),
          },
        ]}
      />
      {!canManage && <RequestErrorToast persistent message={t('identity.permissionRequired')} />}
      {canManage && query.isError && (
        <RequestErrorToast
          message={query.error.message}
          retry={() => void query.refetch()}
        />
      )}
      {query.data?.syncedAtDisplay && (
        <p className='text-xs text-muted-foreground'>
          {t('procurementPricing.syncedAt', { date: query.data.syncedAtDisplay })}
        </p>
      )}
      <TableViewport ref={scrollRef} data-testid='model-pricing-table-scroll'>
        <DataTableRows
          table={table}
          label={tr('catalog')}
          loading={canManage && query.isPending}
          className='min-w-220'
          stickyHeader
          headClassName='bg-card shadow-[inset_0_-1px_0_0_var(--border)]'
          empty={
            <div className='flex h-28 items-center px-2 text-muted-foreground lg:justify-center'>
              {tr(entries.length ? 'noResults' : 'empty')}
            </div>
          }
        />
      </TableViewport>
      <DataTablePagination table={table} className='shrink-0' />
      {syncOpen && query.data && (
        <PricingSyncDialog
          catalog={query.data}
          pending={pending}
          onPendingChange={setPending}
          onClose={() => setSyncOpen(false)}
          onSynced={async () => {
            setSyncOpen(false)
            await onWritten()
            const refreshed = await query.refetch()
            if (refreshed.isError)
              toast.warning(t('gatewayModels:syncRefreshFailed'), {
                id: 'model-pricing-sync-refresh',
              })
          }}
        />
      )}
      {editor && (
        <PriceEditor
          key={editor.id}
          entry={editor}
          entries={entries}
          providers={providers}
          pending={pending}
          available={!unavailable && !query.isFetching}
          onClose={() => {
            if (!pending) setEditor(null)
          }}
          onRestoreFocus={restoreFocus}
          onApply={write}
        />
      )}
      <ConfirmDialog
        open={!!removing}
        onOpenChange={(open) => {
          if (!open && !pending) setRemoving(null)
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          restoreFocus()
        }}
        title={t(removalAction === 'delete' ? 'gatewayModels:delete' : 'procurementPricing.reset')}
        desc={t(
          removalAction === 'delete' ? 'gatewayModels:deleteConfirm' : 'procurementPricing.resetConfirm',
          { model: removing?.model }
        )}
        confirmText={t(removalAction === 'delete' ? 'gatewayModels:delete' : 'procurementPricing.reset')}
        destructive
        isLoading={pending}
        handleConfirm={() => {
          if (!removing) return
          trigger.current = addRef.current
          void write(removing, removalAction)
        }}
      />
    </ConfigurationSection>
  )
}
