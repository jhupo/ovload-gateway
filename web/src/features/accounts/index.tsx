import { RequestErrorToast } from '@/components/request-error-toast'
import { useEffect, useState } from 'react'
import { useColumnVisibility } from '@/components/data-table/use-column-visibility'
import { useIsMobile } from '@/hooks/use-mobile'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import {
  type ColumnFiltersState,
  type PaginationState,
  type SortingState,
  flexRender,
  getCoreRowModel,
  useReactTable,
} from '@tanstack/react-table'
import {
  CircleAlert,
  CircleCheck,
  CirclePause,
  Layers,
  Pencil,
  Plus,
  RefreshCw,
  Trash2,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { ApiError } from '@/api/errors'
import {
  settingsFor,
  upstreamAccounts,
  type UpstreamAccount,
} from '@/api/upstream-accounts'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { accountProviders } from '@/lib/upstream-platforms'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Checkbox } from '@/components/ui/checkbox'
import { Skeleton } from '@/components/ui/skeleton'
import { ConfirmDialog } from '@/components/confirm-dialog'
import {
  DataTableBulkActions,
  DataTableFrame,
  DataTablePagination,
  DataTableToolbar,
} from '@/components/data-table'
import { DataTableRows } from '@/components/data-table/rows'
import { MetricContent } from '@/components/metric-card'
import { Main } from '@/components/layout/main'
import { QueryState } from '@/components/query-state'
import { AccountBatchEditor } from './batch-editor'
import { AccountConcurrencyDialog } from './concurrency-dialog'
import { AccountConnectionTest } from './connection-test'
import { AccountDetails } from './details'
import { AccountEditor } from './editor'
import { AccountOnboarding } from './onboarding'
import type { AccountPanel } from './panels'
import { accountColumns } from './columns'
import {
  AccountCapacityButton,
  AccountGroups,
  AccountIdentity,
  AccountPlan,
  AccountQuotaCell,
  AccountStatus,
  QuotaSummary,
  AccountProvider,
} from './presentation'
import { invalidateAccountQueries } from './query-cache'

type AccountAction = 'toggle' | 'refresh' | 'quota' | 'recover' | 'quality'
type Command = { owner: string } & (
  | { action: AccountAction; account: UpstreamAccount }
  | { action: 'delete'; accounts: UpstreamAccount[] }
)
const route = getRouteApi('/_authenticated/accounts/')

function focusAccount(id?: string) {
  requestAnimationFrame(() => {
    const actions = id
      ? document.querySelectorAll<HTMLElement>(`[data-account-actions="${CSS.escape(id)}"]`)
      : []
    const visibleAction = Array.from(actions).find((action) => action.getClientRects().length)
    const target = visibleAction ?? document.getElementById('account-add')
    target?.focus()
  })
}
export function Accounts() {
  const owner = useIdentitySession((state) => state.session?.id)
  return <AccountsContent key={owner ?? 'signed-out'} />
}
function AccountsContent() {
  const routeSearch = route.useSearch()
  const navigate = route.useNavigate()
  const { t, i18n } = useTranslation()
  const tr = (key: string, values?: { name: string }) => t(`upstreamAccounts.${key}`, values)
  const owner = useIdentitySession((state) => state.session?.id)
  useIdentitySession((state) => state.grants)
  const canRead = allows('provider_accounts.read')
  const canManage = allows('provider_accounts.manage')
  const client = useQueryClient()
  const [pagination, setPagination] = useState<PaginationState>({
    pageIndex: 0,
    pageSize: 10,
  })
  const provider = routeSearch.provider ?? 'all'
  const status = routeSearch.status ?? 'all'
  const group = routeSearch.group ?? 'all'
  const filters: ColumnFiltersState = [
    ...(routeSearch.qualityStates?.length ? [{ id: 'qualityStates', value: routeSearch.qualityStates }] : []),
    ...(provider !== 'all' ? [{ id: 'provider', value: [provider] }] : []),
    ...(status !== 'all' ? [{ id: 'status', value: [status] }] : []),
  ]
  const [sorting, setSorting] = useState<SortingState>([])
  const compact = useIsMobile(1280)
  const { columnVisibility, onColumnVisibilityChange, frameRef } = useColumnVisibility(
    { capacity: false },
    compact ? undefined : { expiresAt: 1340, lastUsedAt: 1190, usage: 1080 }
  )
  const search = routeSearch.query ?? ''
  const [editor, setEditor] = useState<UpstreamAccount | null>(null)
  const [onboarding, setOnboarding] = useState<{
    account?: UpstreamAccount
  } | null>(null)
  const [detail, setDetail] = useState<{
    account: UpstreamAccount
    panel: AccountPanel
  } | null>(null)
  const showDetail = (
    account: UpstreamAccount,
    panel: AccountPanel = 'usage'
  ) => setDetail({ account, panel })
  const [rowSelection, setRowSelection] = useState<Record<string, boolean>>({})
  const [testing, setTesting] = useState<UpstreamAccount | null>(null)
  const [concurrency, setConcurrency] = useState<UpstreamAccount | null>(null)
  const [batch, setBatch] = useState<{
    accounts: UpstreamAccount[]
    revision: number
  } | null>(null)
  const [deleting, setDeleting] = useState<UpstreamAccount[]>([])
  const params = new URLSearchParams({
    page: String(pagination.pageIndex + 1),
    pageSize: String(pagination.pageSize),
  })
  if (search.trim()) params.set('search', search.trim())
  if (group !== 'all') params.set('groupId', group)
  for (const filter of filters) {
    const values = filter.value as string[]
    if (values.length) params.set(filter.id, values.join(','))
  }
  if (sorting[0]) {
    params.set('sortBy', sorting[0].id)
    params.set('sortDirection', sorting[0].desc ? 'desc' : 'asc')
  }
  const selectionScope = params.toString()
  useEffect(() => {
    setRowSelection({})
  }, [selectionScope])
  const directory = useQuery({
    queryKey: ['upstream-accounts', owner, params.toString()],
    queryFn: ({ signal }) => upstreamAccounts.list(params, signal),
    enabled: !!owner && canRead,
    refetchInterval: 15_000,
    retry: false,
  })
  const counts = directory.data?.summary
  const summary = counts
    ? {
        total: counts.total,
        normal: counts.normal,
        limited: counts.quotaExhausted + counts.rateLimited,
        attention: counts.disabled + counts.error,
      }
    : undefined
  const refresh = () => invalidateAccountQueries(client, owner)
  const mutation = useMutation({
    mutationFn: async (command: Command) => {
      if (useIdentitySession.getState().session?.id !== command.owner)
        throw new Error(tr('sessionChanged'))
      switch (command.action) {
        case 'quality': {
          const loading = toast.loading(tr('probing'))
          try {
            return await upstreamAccounts.runQualityProbe(command.account.id)
          } finally {
            toast.dismiss(loading)
          }
        }
        case 'delete': {
          const byProvider = new Map<string, string[]>()
          for (const { provider, id } of command.accounts) {
            const ids = byProvider.get(provider)
            if (ids) ids.push(id)
            else byProvider.set(provider, [id])
          }
          for (const [provider, ids] of byProvider) {
            if (useIdentitySession.getState().session?.id !== command.owner)
              throw new Error(tr('sessionChanged'))
            await upstreamAccounts.removeMany(provider, ids)
          }
          return
        }
        case 'recover':
          return upstreamAccounts.recover(command.account.id)
        case 'refresh':
          return upstreamAccounts.refresh(command.account.id)
        case 'quota':
          return upstreamAccounts.refreshQuota(command.account.id)
        case 'toggle':
          return upstreamAccounts.update(
            command.account,
            {
              ...settingsFor(command.account),
              enabled: !command.account.enabled,
            },
            command.account.outboundProxyId ?? ''
          )
      }
    },
    retry: false,
    onSuccess: async (_, command) => {
      if (useIdentitySession.getState().session?.id !== command.owner) return
      await invalidateAccountQueries(client, command.owner)
      if (useIdentitySession.getState().session?.id !== command.owner) return
      if (command.action === 'delete') {
        setDeleting([])
        setRowSelection({})
        focusAccount()
      }
      if (command.action === 'quality') {
        toast.success(tr('probeComplete'), { id: 'upstream-account-command' })
      } else toast.success(tr('saved'))
    },
    onError: (error, command) => {
      if (useIdentitySession.getState().session?.id !== command.owner) return
      if (command.action === 'delete') {
        setDeleting([])
        setRowSelection({})
      }
      if (command.action === 'delete' || command.action === 'refresh' || command.action === 'quality') {
        void invalidateAccountQueries(client, command.owner)
      }
      toast.error(
        error instanceof ApiError && error.status === 409
          ? tr('conflict')
          : error.message,
        { id: 'upstream-account-command' }
      )
    },
  })
  const send = (action: AccountAction, account: UpstreamAccount) => {
    if (owner && !mutation.isPending && !directory.isRefetchError)
      mutation.mutate({ action, account, owner })
  }
  const date = (value: string | null, timeZone?: 'UTC') =>
    value
      ? new Intl.DateTimeFormat(i18n.language, {
          dateStyle: 'short',
          timeStyle: 'short',
          timeZone,
        }).format(new Date(value))
      : tr('unknown')
  const number = (value: number | null) =>
    value === null
      ? tr('unknown')
      : new Intl.NumberFormat(i18n.language).format(value)
  const renderQuota = (
    account: UpstreamAccount,
    side: 'right' | 'bottom',
    fullWidth = false
  ) => (
    <div className={fullWidth ? 'w-full' : 'w-48 max-w-full'}>
      <AccountQuotaCell
        account={account}
        side={side}
        capacity={
          columnVisibility.capacity === false && (
            <AccountCapacityButton account={account} onOpen={setConcurrency} />
          )
        }
      />
    </div>
  )
  const columns = accountColumns({
    canManage,
    pending: mutation.isPending || directory.isRefetchError,
    tr,
    panelLabel: (panel) => t('accounts.' + panel),
    date,
    renderQuota: (account) => renderQuota(account, 'right'),
    onCapacity: setConcurrency,
    onEdit: setEditor,
    onTest: setTesting,
    onReauthorize: (account) => setOnboarding({ account }),
    onDetail: showDetail,
    onDelete: (account) => setDeleting([account]),
    send,
  })
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: directory.data?.items ?? [],
    columns,
    getRowId: (account) => account.id,
    getCoreRowModel: getCoreRowModel(),
    manualFiltering: true,
    manualSorting: true,
    manualPagination: true,
    rowCount: directory.data?.page.total ?? 0,
    enableRowSelection: canManage,
    onRowSelectionChange: setRowSelection,
    enableMultiSort: false,
    state: {
      rowSelection,
      pagination,
      sorting,
      columnFilters: filters,
      columnVisibility: { ...columnVisibility, qualityStates: false },
      globalFilter: search,
    },
    onPaginationChange: setPagination,
    onColumnVisibilityChange,
    onSortingChange: (update) => {
      setSorting(update)
      setPagination((current) => ({ ...current, pageIndex: 0 }))
    },
    onColumnFiltersChange: (update) => {
      const next = typeof update === 'function' ? update(filters) : update
      const value = (id: string) => {
        const selected = (next.find((filter) => filter.id === id)?.value as string[] | undefined)?.at(-1)
        return selected && selected !== 'all' ? selected : undefined
      }
      void navigate({
        search: (previous) => ({
          ...previous,
          provider: value('provider') as typeof previous.provider,
          status: value('status') as typeof previous.status,
          qualityStates: next.find((filter) => filter.id === 'qualityStates')?.value as typeof previous.qualityStates,
        }),
        replace: true,
      })
      setPagination((current) => ({ ...current, pageIndex: 0 }))
    },
    onGlobalFilterChange: (value: string) => {
      void navigate({
        search: (previous) => ({ ...previous, query: value.slice(0, 200) || undefined }),
        replace: true,
      })
      setPagination((current) => ({ ...current, pageIndex: 0 }))
    },
  })
  return (
    <>
      <Main fixed id='content' className='min-h-0'>
        <div
          data-slot='page-heading'
          className='flex flex-wrap items-center justify-between gap-3'
        >
          {/* ai-design-check-ignore-next-line use-shared-looks -- Existing shadcn-admin semantic heading; this project has no Heading component. */}
          <h1 className='text-2xl font-semibold'>{t('accounts.title')}</h1>
          <div className='flex gap-2'>
            <Button
              size='icon-sm'
              variant='outline'
              aria-label={tr('refresh')}
              disabled={!canRead || directory.isFetching}
              onClick={() => void refresh()}
            >
              <RefreshCw className='size-4' />
            </Button>
            {canManage && (
              <Button
                id='account-add'
                size='sm'
                onClick={() => setOnboarding({})}
              >
                <Plus className='size-4' />
                {tr('add')}
              </Button>
            )}
          </div>
        </div>
        {canRead && (
          <dl className='grid shrink-0 grid-cols-2 gap-3 lg:grid-cols-4'>
            {([
              { key: 'total', icon: Layers },
              { key: 'normal', icon: CircleCheck },
              { key: 'limited', icon: CirclePause },
              { key: 'attention', icon: CircleAlert },
            ] as const).map(({ key, icon: Icon }) => {
              const share = summary?.total ? (summary[key] / summary.total) * 100 : null
              return (
                <Card key={key} className='min-w-0 gap-2 p-3 shadow-none sm:p-4'>
                  <MetricContent
                    label={t('accounts.summary.' + key)}
                    value={directory.isPending
                      ? <Skeleton className='h-7 w-12 sm:h-8' />
                      : summary ? number(summary[key]) : '—'}
                    icon={<Icon />}
                  />
                  {share !== null && (
                    <dd className='flex items-center gap-2 text-xs text-muted-foreground tabular-nums'>
                      <div className='hidden h-1 flex-1 overflow-hidden rounded-full bg-muted sm:block' aria-hidden='true'>
                        <div className='h-full rounded-full bg-primary/60' style={{ width: share + '%' }} />
                      </div>
                      {Math.round(share)}%
                    </dd>
                  )}
                </Card>
              )
            })}
          </dl>
        )}
        {!canRead ? (
          <RequestErrorToast persistent message={tr('forbidden')} />
        ) : (
          <div className='flex min-h-0 min-w-0 flex-1 flex-col gap-4'>
            {group !== 'all' && (
              <div className='flex flex-wrap items-center gap-2 text-sm'>
                <Badge variant='outline'>
                  {tr('groups')}: {group}
                </Badge>
                <Button
                  variant='ghost'
                  size='sm'
                  onClick={() => {
                    setPagination((current) => ({ ...current, pageIndex: 0 }))
                    void navigate({
                      search: (previous) => ({ ...previous, group: undefined }),
                      replace: true,
                    })
                  }}
                >
                  {tr('clearGroup')}
                </Button>
              </div>
            )}
            <DataTableToolbar
              table={table}
              searchPlaceholder={tr('search')}
              filters={[
                {
                  columnId: 'provider',
                  title: tr('provider'),
                  options: accountProviders,
                },
                {
                  columnId: 'status',
                  title: tr('status'),
                  options: [
                    'normal',
                    'quota_exhausted',
                    'rate_limited',
                    'disabled',
                    'error',
                  ].map((value) => ({ value, label: tr(`statuses.${value}`) })),
                },
                {
                  columnId: 'qualityStates',
                  title: tr('quality'),
                  options: ['normal', 'suspected', 'degraded'].map((value) => ({
                    value, label: tr(`qualityStates.${value}`),
                  })),
                },
              ]}
            />
            {directory.isRefetchError && (
              <QueryState error={directory.error} retry={directory.refetch} busy={directory.isFetching} />
            )}
            <DataTableFrame
              frameRef={frameRef}
              table={table}
              label={tr('title')}
              loading={directory.isPending}
              error={directory.isLoadingError ? (
                <QueryState error={directory.error} retry={directory.refetch} />
              ) : undefined}
              empty={tr('empty')}
              viewportClassName='@container'
              pagination={
                <DataTablePagination table={table} className='shrink-0' />
              }
              renderRows={() => !compact ? (
                <DataTableRows
                  table={table}
                  label={tr('title')}
                  loading={directory.isPending}
                  className='min-w-full'
                  stickyHeader
                  headClassName='h-10 bg-card px-2.5 text-xs'
                  cellClassName='px-2.5 py-2.5 whitespace-nowrap'
                  rowClassName='bg-card hover:bg-muted data-[state=selected]:bg-muted'
                />
              ) : (
                <div className='divide-y'>
                  {directory.isPending && <QueryState />}
                  {table.getRowModel().rows.map((row) => (
                    <article
                      key={row.id}
                      data-state={row.getIsSelected() ? 'selected' : undefined}
                      className='space-y-3 p-4 data-[state=selected]:bg-muted/50'
                    >
                      <div className='flex items-start justify-between gap-2.5'>
                        {canManage && (
                          <Checkbox
                            className='mt-0.5'
                            aria-label={t('upstreamAccounts.selectAccount', {
                              name: row.original.name,
                            })}
                            checked={row.getIsSelected()}
                            onCheckedChange={(checked) =>
                              row.toggleSelected(!!checked)
                            }
                          />
                        )}
                        <div className='min-w-0 flex-1 text-start'>
                          <AccountIdentity account={row.original} />
                        </div>
                        {row
                          .getVisibleCells()
                          .filter((cell) => cell.column.id === 'actions')
                          .map((cell) => (
                            <div key={cell.id} className='shrink-0'>
                              {flexRender(
                                cell.column.columnDef.cell,
                                cell.getContext()
                              )}
                            </div>
                          ))}
                      </div>
                      <div className='flex flex-wrap items-center gap-1.5 text-xs'>
                        {table.getColumn('status')?.getIsVisible() && (
                          <AccountStatus account={row.original} />
                        )}
                        {table.getColumn('provider')?.getIsVisible() && (
                          <AccountProvider account={row.original} />
                        )}
                        {table.getColumn('planType')?.getIsVisible() && (
                          <AccountPlan account={row.original} />
                        )}
                        {table.getColumn('groups')?.getIsVisible() && (
                          <AccountGroups account={row.original} />
                        )}
                      </div>
                      {table.getColumn('quota')?.getIsVisible() && (
                        <div className='rounded-md bg-muted/30 px-3 py-2'>
                          {renderQuota(row.original, 'bottom', true)}
                        </div>
                      )}
                      {table.getColumn('usage')?.getIsVisible() && (
                        <QuotaSummary account={row.original} horizontal />
                      )}
                      <div className='flex flex-wrap items-center justify-between gap-x-4 gap-y-1 border-t pt-2 text-xs text-muted-foreground tabular-nums'>
                        {table.getColumn('lastUsedAt')?.getIsVisible() && (
                          <span>
                            {tr('lastUsed')}:{' '}
                            {date(row.original.usage.lastUsedAt)}
                          </span>
                        )}
                        {table.getColumn('expiresAt')?.getIsVisible() && (
                          <span>
                            {tr('expires')}:{' '}
                            {date(row.original.accessTokenExpiresAt)}
                          </span>
                        )}
                      </div>
                    </article>
                  ))}
                </div>
              )}
            />
            {canManage && directory.data && !directory.isRefetchError && (
              <DataTableBulkActions table={table} entityName={tr('account')}>
                <Button
                  size='sm'
                  variant='outline'
                  className='h-8'
                  onClick={() =>
                    setBatch({
                      accounts: table
                        .getSelectedRowModel()
                        .rows.map((row) => row.original),
                      revision: directory.data!.configRevision,
                    })
                  }
                >
                  <Pencil className='size-3.5' />
                  {t('upstreamAccounts.batchCount', {
                    count: table.getSelectedRowModel().rows.length,
                  })}
                </Button>
                <Button
                  type='button'
                  size='sm'
                  variant='destructive'
                  className='h-8'
                  onClick={() => setDeleting(table.getSelectedRowModel().rows.map((row) => row.original))}
                >
                  <Trash2 className='size-3.5' />
                  {tr('delete')}
                </Button>
              </DataTableBulkActions>
            )}
          </div>
        )}
        {testing && (
          <AccountConnectionTest
            account={testing}
            onClose={() => {
              setTesting(null)
              focusAccount(testing.id)
            }}
          />
        )}
        <AccountConcurrencyDialog
          account={concurrency}
          onOpenChange={(open) => {
            if (!open) setConcurrency(null)
          }}
        />
        {batch && (
          <AccountBatchEditor
            accounts={batch.accounts}
            revision={batch.revision}
            onClose={() => setBatch(null)}
            onSaved={async () => {
              await refresh()
              if (useIdentitySession.getState().session?.id !== owner) return
              setBatch(null)
              setRowSelection({})
            }}
          />
        )}
        {editor && (
          <AccountEditor
            key={editor.id}
            account={editor}
            onClose={() => {
              setEditor(null)
              focusAccount(editor.id)
            }}
            onSaved={async () => {
              await refresh()
              if (useIdentitySession.getState().session?.id !== owner) return
              setEditor(null)
              focusAccount(editor.id)
            }}
          />
        )}
        {onboarding && (
          <AccountOnboarding
            account={onboarding.account}
            onClose={() => {
              setOnboarding(null)
              focusAccount(onboarding.account?.id)
            }}
            onSaved={async (accountId) => {
              if (useIdentitySession.getState().session?.id !== owner) return
              if (!onboarding.account) {
                setPagination((current) => ({ ...current, pageIndex: 0 }))
                setSorting([])
                setRowSelection({})
                await navigate({
                  search: {},
                  replace: true,
                  // Saving is complete; the onboarding form no longer needs a leave guard.
                  ignoreBlocker: true,
                })
              }
              await refresh()
              if (useIdentitySession.getState().session?.id !== owner) return
              setOnboarding(null)
              focusAccount(accountId ?? onboarding.account?.id)
            }}
          />
        )}
        {detail && (
          <AccountDetails
            key={`${detail.account.id}-${detail.panel}`}
            account={detail.account}
            probingDisabled={mutation.isPending || directory.isRefetchError}
            onProbe={(account) => send('quality', account)}
            panel={detail.panel}
            onClose={() => {
              setDetail(null)
            }}
            restoreFocus={() => focusAccount(detail.account.id)}
          />
        )}
        <ConfirmDialog
          open={deleting.length > 0}
          onOpenChange={(open) => {
            if (!open && !mutation.isPending) setDeleting([])
          }}
          title={tr('delete')}
          desc={deleting.length > 1
            ? t('upstreamAccounts.deleteManyConfirmation', { count: deleting.length })
            : tr('deleteConfirmation')}
          confirmText={tr('delete')}
          destructive
          isLoading={mutation.isPending}
          handleConfirm={() => {
            if (deleting.length && owner && canManage && !mutation.isPending && !directory.isRefetchError)
              mutation.mutate({ action: 'delete', accounts: deleting, owner })
          }}
        />
      </Main>
    </>
  )
}
