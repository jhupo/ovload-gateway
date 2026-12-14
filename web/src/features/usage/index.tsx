import { RequestErrorToast } from '@/components/request-error-toast'
import { useCallback, useEffect, useEffectEvent, useMemo, useRef, useState } from 'react'
import {
  keepPreviousData,
  useMutation,
  useQuery,
  useQueryClient,
} from '@tanstack/react-query'
import {
  type ColumnDef,
  type ColumnFiltersState,
  type PaginationState,
  type VisibilityState,
  getCoreRowModel,
  useReactTable,
} from '@tanstack/react-table'
import { Download, Eye, RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  listAccountGroupOptions,
  type AccountGroupOption,
} from '@/api/account-groups'
import {
  observability,
  observationWindow,
  type DiagnosticDimension,
  type ObservationRange,
  type UsageRecord,
} from '@/api/observability'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { calendarDate, calendarDayStart, addCalendarDays } from '@/lib/calendar'
import {
  accountProviderLabel as providerLabel,
  accountProviders as usageProviders,
} from '@/lib/upstream-platforms'
import { useErrorToast } from '@/hooks/use-error-toast'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { DataTableSingleFilter } from '@/components/data-table'
import { DataTableToolbarLayout } from '@/components/data-table/toolbar-layout'
import { DataTableViewOptions } from '@/components/data-table/view-options'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { QueryState } from '@/components/query-state'
import { DateFilter } from '@/components/date-filter'
import { exportUsageRecords } from './export-usage'
import { RequestDetail } from './request-detail'
import { Settlement } from './settlement'
import {
  UsageBillingCell,
  UsageLatencyCell,
  UsageModelCell,
  UsageTimeCell,
  UsageTokenCell,
  UsageTransportCell,
} from './usage-cells'
import { UsageInsightsGrid } from './usage-insights-grid'
import { UsageSummaryCards } from './usage-summary-cards'
import { UserRanking, type RankingRow } from './user-ranking'
import { UsageRecordsTable, UsageStatus } from './records-table'

const providerOptions = usageProviders
const refreshCadences = ['10000', '30000', 'off'] as const
type RefreshCadence = (typeof refreshCadences)[number]

export function UsageStatistics() {
  const owner = useIdentitySession((state) => state.session?.id)
  return <UsageContent key={owner ?? 'signed-out'} />
}

function UsageContent() {
  const queryClient = useQueryClient()
  const timeZone = useSiteTimezone()
  const { t } = useTranslation()
  const tr = useCallback((key: string) => t(`usage.${key}`), [t])
  const session = useIdentitySession((state) => state.session)
  useIdentitySession((state) => state.grants)
  const canRead = session?.audience === 'management' && allows('usage.read')
  const [range, setRange] = useState<ObservationRange | 'custom'>('7d')
  const [asOf, setAsOf] = useState(Date.now)
  const [cadence, setCadence] = useState<RefreshCadence>('10000')
  const [from, setFrom] = useState(() => calendarDate(Date.now(), timeZone))
  const [to, setTo] = useState(from)
  const [search, setSearch] = useState('')
  const [filters, setFilters] = useState<ColumnFiltersState>([])
  const [visibility, setVisibility] = useState<VisibilityState>({
    id: false,
    clientIp: false,
    route: false,
    group: false,
    credential: false,
    settlement: false,
    provider: false,
    transport: false,
  })
  const [pagination, setPagination] = useState<PaginationState>({
    pageIndex: 0,
    pageSize: 10,
  })
  const [selected, setSelected] = useState<UsageRecord | null>(null)
  const [tab, setTab] = useState('requests')
  const [dimension, setDimension] = useState<DiagnosticDimension>('model')
  const [rankingUser, setRankingUser] = useState<RankingRow | null>(null)
  const returnFocus = useRef<HTMLButtonElement | null>(null)
  const fromMs = calendarDayStart(from, timeZone)
  const toMs = to ? calendarDayStart(addCalendarDays(to, 1), timeZone) : NaN
  const invalid =
    range === 'custom' &&
    (!Number.isFinite(fromMs) ||
      !Number.isFinite(toMs) ||
      fromMs >= toMs ||
      Date.parse(to) - Date.parse(from) >= 31 * 86_400_000)
  useErrorToast(invalid ? tr('invalidRange') : undefined, 'usage-range')
  const time =
    range === 'custom'
      ? new URLSearchParams(
          invalid
            ? {}
            : {
                startTime: new Date(fromMs).toISOString(),
                endTime: new Date(toMs).toISOString(),
              }
        )
      : observationWindow(range, asOf)
  const provider = (
    filters.find((filter) => filter.id === 'provider')?.value as
      | string[]
      | undefined
  )?.[0]
  const filterValue = (id: string) =>
    (filters.find((f) => f.id === id)?.value as string[] | undefined)?.[0] ??
    'all'
  const groups = useQuery({
    queryKey: ['usage-group-options', session?.id],
    queryFn: async ({ signal }) => {
      const items: AccountGroupOption[] = []
      for (let page = 1; ; page++) {
        const result = await listAccountGroupOptions(
          { page, pageSize: 100 },
          signal
        )
        items.push(...result.items)
        if (page >= result.page.totalPages) return items
      }
    },
    enabled: canRead && allows('provider_accounts.read'),
    retry: false,
  })
  useErrorToast(groups.error?.message, 'usage-group-options')
  const summaryParams = new URLSearchParams(time)
  if (provider) summaryParams.set('provider', provider)
  const rankingParams = new URLSearchParams(summaryParams)
  if (tab !== 'ranking') {
    if (search.trim()) summaryParams.set('userEmail', search.trim())
    if (filterValue('group') !== 'all')
      summaryParams.set('groupId', filterValue('group'))
    if (filterValue('billingMode') !== 'all')
      summaryParams.set('billingMode', filterValue('billingMode'))
    if (rankingUser) {
      summaryParams.set('userId', rankingUser.user_id)
      summaryParams.set('tenantId', rankingUser.tenant_id)
    }
  }
  const params = new URLSearchParams(summaryParams)
  params.set('status', tab === 'errors' ? 'error' : 'all')
  params.set('currentPage', String(pagination.pageIndex + 1))
  params.set('pageSize', String(pagination.pageSize))
  if (search.trim()) params.set('userEmail', search.trim())
  if (filterValue('group') !== 'all')
    params.set('groupId', filterValue('group'))
  if (filterValue('billingMode') !== 'all')
    params.set('billingMode', filterValue('billingMode'))
  if (rankingUser) {
    params.set('userId', rankingUser.user_id)
    params.set('tenantId', rankingUser.tenant_id)
  }
  const recordScope = new URLSearchParams(params)
  if (range !== 'custom') {
    for (const name of time.keys()) recordScope.delete(name)
  }
  const recordScopeKey = `${range}:${recordScope}`
  const records = useQuery({
    queryKey: [
      'admin-observability',
      session?.id,
      'records',
      recordScopeKey,
      params.toString(),
    ],
    queryFn: ({ signal }) => observability.records(params, signal),
    enabled: canRead && !invalid && tab !== 'ranking',
    retry: false,
    placeholderData: (previous, query) =>
      query?.queryKey[3] === recordScopeKey ? previous : undefined,
  })
  const summary = useQuery({
    queryKey: [
      'admin-observability',
      session?.id,
      'usage-summary',
      summaryParams.toString(),
    ],
    queryFn: ({ signal }) => observability.summary(summaryParams, signal),
    enabled: canRead && !invalid,
    retry: false,
    placeholderData: keepPreviousData,
  })
  const insightsOverview = useQuery({
    queryKey: [
      'admin-observability',
      session?.id,
      'insights-overview',
      summaryParams.toString(),
    ],
    queryFn: ({ signal }) =>
      observability.insightsOverview(summaryParams, signal),
    enabled: canRead && !invalid,
    retry: false,
    placeholderData: keepPreviousData,
  })
  const diagParams = new URLSearchParams(time)
  if (provider) diagParams.set('provider', provider)
  diagParams.set('dimension', dimension)
  const insightsDiagnostics = useQuery({
    queryKey: [
      'admin-observability',
      session?.id,
      'insights-diagnostics',
      diagParams.toString(),
    ],
    queryFn: ({ signal }) =>
      observability.insightsDiagnostics(diagParams, signal),
    enabled: canRead && !invalid,
    retry: false,
    placeholderData: keepPreviousData,
  })
  const refresh = () => {
    if (range !== 'custom') {
      setAsOf(Date.now())
      return
    }
    if (tab === 'ranking') {
      void queryClient.invalidateQueries(
        { queryKey: ['user-usage-ranking', session?.id] },
        { cancelRefetch: false }
      )
    } else {
      void records.refetch({ cancelRefetch: false })
    }
    void summary.refetch({ cancelRefetch: false })
    void insightsOverview.refetch({ cancelRefetch: false })
    void insightsDiagnostics.refetch({ cancelRefetch: false })
  }
  const refreshWhileVisible = useEffectEvent(() => {
    if (document.visibilityState === 'visible') refresh()
  })
  useEffect(() => {
    if (!canRead || invalid || cadence === 'off') return
    const timer = window.setInterval(() => refreshWhileVisible(), Number(cadence))
    return () => window.clearInterval(timer)
  }, [canRead, invalid, cadence])
  const exportController = useRef<AbortController | null>(null)
  useEffect(() => () => exportController.current?.abort(), [])
  const exportRecords = useMutation({
    mutationFn: async () => {
      if (!session?.id || exportController.current) return
      const request = new AbortController()
      exportController.current = request
      try {
        await exportUsageRecords({ params, owner: session.id, signal: request.signal, t })
      } catch (error) {
        if (!request.signal.aborted && useIdentitySession.getState().session?.id === session.id)
          toast.error(error instanceof Error ? error.message : t('errors.something_went_wrong'))
      } finally {
        exportController.current = null
      }
    },
  })
  const resetPage = () =>
    setPagination((current) => ({ ...current, pageIndex: 0 }))
  const setFilter = (id: string, value: string) => {
    setFilters((current) => [
      ...current.filter((filter) => filter.id !== id),
      ...(value === 'all' ? [] : [{ id, value: [value] }]),
    ])
    resetPage()
  }
  const openRecord = useCallback((record: UsageRecord, trigger: HTMLButtonElement) => {
    returnFocus.current = trigger
    setSelected(record)
  }, [])
  const columns = useMemo<ColumnDef<UsageRecord>[]>(() => [
    {
      id: 'user',
      accessorKey: 'userName',
      header: tr('user'),
      cell: ({ row: { original: r } }) => (
        <div className='max-w-44 space-y-1'>
          <div className='truncate' title={r.userName ?? r.userId ?? undefined}>
            {r.userName ?? r.userId ?? '—'}
          </div>
          <div
            className='truncate text-xs text-muted-foreground'
            title={r.userEmail ?? undefined}
          >
            {r.userEmail}
          </div>
        </div>
      ),
    },
    {
      id: 'group',
      header: tr('group'),
      accessorFn: (r) => r.routingGroupNamesSnapshot.join(', '),
      cell: ({ row: { original: r } }) => (
        <span
          className='block max-w-40 truncate'
          title={r.routingGroupNamesSnapshot.join(', ')}
        >
          {r.routingGroupNamesSnapshot.join(', ') || '—'}
        </span>
      ),
    },
    {
      id: 'credential',
      accessorKey: 'clientApiKeyName',
      header: tr('credential'),
      cell: ({ row: { original: r } }) => (
        <span
          className='block max-w-44 truncate'
          title={r.clientApiKeyName ?? undefined}
        >
          {r.clientApiKeyName ?? t('adminObservability.unknown')}
        </span>
      ),
    },
    {
      id: 'account',
      accessorKey: 'accountName',
      header: tr('account'),
      cell: ({ row: { original: r } }) => {
        const name = r.accountName ?? r.accountId ?? t('adminObservability.unknown')
        const plat = providerLabel(r.provider, '')
        return (
          <div className='max-w-36 space-y-0.5'>
            <div className='truncate text-xs font-medium' title={name}>
              {name}
            </div>
            {plat && (
              <div className='truncate text-[11px] text-muted-foreground'>
                {plat}
              </div>
            )}
          </div>
        )
      },
    },
    {
      id: 'provider',
      accessorKey: 'provider',
      header: tr('provider'),
      cell: ({ row }) =>
        providerLabel(row.original.provider, t('adminObservability.unknown')),
    },
    {
      id: 'model',
      accessorKey: 'model',
      header: tr('model'),
      cell: ({ row }) => <UsageModelCell record={row.original} />,
    },
    {
      id: 'route',
      accessorKey: 'route',
      header: tr('endpoint'),
      cell: ({ row }) => (
        <span className='font-mono text-xs'>{row.original.route}</span>
      ),
    },
    {
      id: 'transport',
      header: tr('transport'),
      cell: ({ row }) => <UsageTransportCell record={row.original} />,
    },
    {
      id: 'tokens',
      header: tr('token'),
      cell: ({ row }) => <UsageTokenCell record={row.original} />,
    },
    {
      id: 'billing',
      header: tr('billing'),
      cell: ({ row }) => <UsageBillingCell record={row.original} />,
    },
    {
      id: 'latency',
      header: tr('latency'),
      cell: ({ row }) => <UsageLatencyCell record={row.original} />,
    },
    {
      id: 'settlement',
      header: tr('settlement'),
      cell: ({ row }) => <Settlement record={row.original} />,
    },
    {
      id: 'status',
      accessorKey: 'logicalOutcome',
      header: tr('status'),
      cell: ({ row }) => <UsageStatus record={row.original} />,
    },
    {
      id: 'time',
      accessorKey: 'createdAt',
      header: tr('time'),
      cell: ({ row }) => (
        <UsageTimeCell
          value={row.original.createdAtDisplay}
          datetime={row.original.createdAt}
        />
      ),
    },
    { id: 'id', accessorKey: 'id', header: tr('requestId') },
    { id: 'clientIp', accessorKey: 'clientIp', header: tr('ip') },
    {
      id: 'actions',
      meta: { rowActions: true },
      enableHiding: false,
      header: () => <span className='sr-only'>{t('common.actions')}</span>,
      cell: ({ row }) => (
        <Button
          size='icon'
          variant='ghost'
          className='size-8'
          aria-label={`${tr('viewRecord')} ${row.id}`}
          data-request-id={row.id}
          onClick={(event) => openRecord(row.original, event.currentTarget)}
        >
          <Eye className='size-4' />
        </Button>
      ),
    },
  ], [openRecord, t, tr])
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: records.data?.items ?? [],
    columns,
    getRowId: (record) => record.id,
    getCoreRowModel: getCoreRowModel(),
    manualPagination: true,
    manualFiltering: true,
    manualSorting: true,
    rowCount: records.data?.total ?? 0,
    enableSorting: false,
    state: {
      pagination,
      columnFilters: filters,
      globalFilter: search,
      columnVisibility: visibility,
    },
    onPaginationChange: (update) =>
      setPagination((current) => {
        const next = typeof update === 'function' ? update(current) : update
        return next.pageSize === current.pageSize
          ? next
          : { ...next, pageIndex: 0 }
      }),
    onColumnVisibilityChange: setVisibility,
    onGlobalFilterChange: (value: string) => {
      setSearch(value.slice(0, 200))
      resetPage()
    },
    onColumnFiltersChange: (update) => {
      setFilters((current) =>
        (typeof update === 'function' ? update(current) : update).map(
          (filter) => ({
            ...filter,
            value: (filter.value as string[]).slice(-1),
          })
        )
      )
      resetPage()
    },
  })
  return (
    <>
      <Header fixed className='bg-background' />
      <Main id='content'>
        <div
          data-slot='page-heading'
          className='flex flex-wrap items-center justify-between gap-3'
        >
          <h1 className='text-2xl font-semibold'>{tr('title')}</h1>
          <div className='flex flex-wrap items-center gap-2'>
            <Select
              value={range}
              onValueChange={(value: ObservationRange | 'custom') => {
                setRange(value)
                setAsOf(Date.now())
                resetPage()
              }}
            >
              <SelectTrigger
                size='sm'
                aria-label={tr('time')}
                className='w-32 sm:w-36'
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {(['today', '24h', '7d', '30d', 'custom'] as const).map(
                  (value) => (
                    <SelectItem key={value} value={value}>
                      {value === 'custom'
                        ? tr('custom')
                        : t(`dashboard.ranges.${value}`)}
                    </SelectItem>
                  )
                )}
              </SelectContent>
            </Select>
            <Select
              value={cadence}
              onValueChange={(value: RefreshCadence) => setCadence(value)}
            >
              <SelectTrigger
                size='sm'
                aria-label={t('adminObservability.refreshCadence')}
                className='w-32'
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {refreshCadences.map((value) => (
                  <SelectItem key={value} value={value}>
                    {value === 'off'
                      ? t('adminObservability.refreshOff')
                      : t('adminObservability.refreshEvery', {
                          seconds: Number(value) / 1000,
                        })}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              size='icon-sm'
              variant='outline'
              aria-label={t('adminObservability.refresh')}
              disabled={
                !canRead || invalid || records.isFetching || summary.isFetching
              }
              onClick={refresh}
            >
              <RefreshCw className='size-4' />
            </Button>
            <Button
              variant='outline'
              size='sm'
              disabled={
                !canRead ||
                invalid ||
                tab === 'ranking' ||
                exportRecords.isPending
              }
              onClick={() => exportRecords.mutate()}
            >
              <Download className='size-4' />
              {tr('export')}
            </Button>
          </div>
        </div>
        {!canRead ? (
          <RequestErrorToast persistent message={t('adminObservability.forbidden')} />
        ) : (
          <>
            {range === 'custom' && (
              <div className='flex flex-wrap gap-2'>
                <DateFilter
                  value={from}
                  label={tr('from')}
                  onChange={(value) => {
                    setFrom(value)
                    resetPage()
                  }}
                />
                <DateFilter
                  value={to}
                  label={tr('to')}
                  onChange={(value) => {
                    setTo(value)
                    resetPage()
                  }}
                />
              </div>
            )}
            {invalid ? (
              <p role='alert' className='sr-only'>
                {tr('invalidRange')}
              </p>
            ) : (
              <>
                <div className='space-y-4'>
                  {(summary.error || insightsOverview.error || insightsDiagnostics.error) && (
                    <QueryState
                      error={summary.error ?? insightsOverview.error ?? insightsDiagnostics.error}
                      retry={refresh}
                      busy={summary.isFetching || insightsOverview.isFetching || insightsDiagnostics.isFetching}
                    />
                  )}
                  <UsageSummaryCards data={summary.data} loading={summary.isPending} />
                  <UsageInsightsGrid
                    overview={insightsOverview.data}
                    overviewLoading={insightsOverview.isPending}
                    diagnostics={insightsDiagnostics.data}
                    diagnosticsLoading={insightsDiagnostics.isPending}
                    dimension={dimension}
                    onDimensionChange={setDimension}
                  />
                </div>
                <section className='rounded-xl border border-border/70 bg-card p-4 shadow-xs sm:p-5'>
                <Tabs
                  value={tab}
                  onValueChange={(value) => {
                    setTab(value)
                    if (value === 'errors')
                      setFilters((current) =>
                        current.filter((filter) => filter.id !== 'status')
                      )
                    resetPage()
                  }}
                  className='gap-4'
                >
                  <div className='flex flex-wrap items-center justify-between gap-2'>
                    <TabsList
                      aria-label={tr('title')}
                      className='max-w-full rounded-none border-b bg-transparent p-0 [&>button]:min-h-11 [&>button]:flex-auto [&>button]:whitespace-normal max-sm:[&>button]:px-1.5 max-sm:[&>button]:text-xs [&>button]:rounded-none [&>button]:border-0 [&>button]:border-b-2 [&>button]:border-transparent [&>button]:bg-transparent [&>button]:shadow-none [&>button[data-state=active]]:border-foreground'
                    >
                      <TabsTrigger value='requests'>
                        {tr('requestDetails')}
                      </TabsTrigger>
                      <TabsTrigger value='errors'>
                        {t('adminObservability.nonSuccess')}
                      </TabsTrigger>
                      <TabsTrigger value='ranking'>{tr('ranking')}</TabsTrigger>
                    </TabsList>
                    <span className='text-xs text-muted-foreground'>
                      {summary.data?.analytics.generatedAtDisplay ??
                        t('adminObservability.unknown')}
                    </span>
                  </div>
                  <TabsContent value='ranking'>
                    <UserRanking
                      params={rankingParams}
                      onSelect={(row) => {
                        setRankingUser(row)
                        setSearch(row.email)
                        setTab('requests')
                        resetPage()
                      }}
                    />
                  </TabsContent>
                  <TabsContent value={tab === 'errors' ? 'errors' : 'requests'}>
                    <div className='relative flex min-h-0 flex-col gap-4 [&_td]:px-2.5 [&_td]:py-2.5 [&_th]:px-2.5'>
                      <DataTableToolbarLayout
                        actions={<DataTableViewOptions table={table} />}
                      >
                        <Input
                          aria-label={tr('userEmail')}
                          placeholder={tr('userEmail')}
                          value={search}
                          onChange={(event) => {
                            setSearch(event.target.value.slice(0, 200))
                            setRankingUser(null)
                            resetPage()
                          }}
                          className='h-8 w-full sm:w-56'
                        />
                        <DataTableSingleFilter
                          title={tr('group')}
                          value={filterValue('group')}
                          onValueChange={(v) => setFilter('group', v)}
                          options={(groups.data ?? []).map((g) => ({
                            value: g.id,
                            label: g.name,
                          }))}
                        />
                        <DataTableSingleFilter
                          title={tr('billingMode')}
                          value={filterValue('billingMode')}
                          onValueChange={(v) => setFilter('billingMode', v)}
                          options={['wallet', 'subscription'].map((v) => ({
                            value: v,
                            label: tr(`fundingSources.${v}`),
                          }))}
                        />
                        <DataTableSingleFilter
                          title={tr('provider')}
                          value={provider ?? 'all'}
                          onValueChange={(v) => setFilter('provider', v)}
                          options={providerOptions}
                        />
                      </DataTableToolbarLayout>
                      {records.isError && (
                        <QueryState error={records.error} retry={records.refetch} busy={records.isFetching} />
                      )}
                      <UsageRecordsTable
                        table={table}
                        errorsOnly={tab === 'errors'}
                        pending={records.isPending}
                        fetching={records.isFetching}
                        failed={records.isLoadingError}
                        onSelect={openRecord}
                      />
                    </div>
                  </TabsContent>
                </Tabs>
                </section>
              </>
            )}
          </>
        )}
        <RequestDetail
          request={selected}
          owner={session?.id}
          canRead={canRead}
          onClose={() => setSelected(null)}
          returnFocus={returnFocus}
        />
      </Main>
    </>
  )
}
