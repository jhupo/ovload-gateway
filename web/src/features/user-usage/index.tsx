import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import {
  functionalUpdate,
  getCoreRowModel,
  useReactTable,
  type SortingState,
  type VisibilityState,
} from '@tanstack/react-table'
import {
  Download,
  Ellipsis,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  exportCustomerUsage,
  getUsageOptions,
  getCustomerUsageSummary,
  getCustomerUsageTrend,
  listCustomerUsage,
  type CustomerUsageFilter,
  type UsageOutcome,
} from '@/api/customer-usage'
import { downloadBlob } from '@/lib/download'
import { useIdentitySession } from '@/stores/identity-session'
import { calendarDate, calendarDayStart } from '@/lib/calendar'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { DataTableFrame } from '@/components/data-table'
import { Badge } from '@/components/ui/badge'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Skeleton } from '@/components/ui/skeleton'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { MobileRequest } from './request-summary'
import { Button } from '@/components/ui/button'
import { QueryState } from '@/components/query-state'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { CursorPagination } from '@/components/data-table/pagination'
import { Main } from '@/components/layout/main'
import { useUsageColumns } from './columns'
import { UsageSummaryCards } from './summary-cards'
import { UsageTrend } from './trend'
import { UsageLookup } from './usage-lookup'
import { useUsageFormat } from './format'

type Range = 'today' | '24h' | '7d' | '30d'
const ranges: Range[] = ['today', '24h', '7d', '30d']
const defaultSort = 'time_desc'
const outcomes: UsageOutcome[] = [
  'running',
  'succeeded',
  'failed',
  'cancelled',
  'incomplete',
]
const filterColumnId = (key: string) => (key === 'group_id' ? 'group_name' : key)

function windowFor(range: Range, now: number, timeZone: string) {
  const end = new Date(now)
  const start = new Date(
    now - (range === '30d' ? 30 : range === '7d' ? 7 : 1) * 86_400_000
  )
  if (range === 'today')
    start.setTime(calendarDayStart(calendarDate(now, timeZone), timeZone))
  return { from: start.toISOString(), to: end.toISOString() }
}
function Action({
  label,
  children,
  ...props
}: {
  label: string
  children: ReactNode
  onClick: () => void
  disabled?: boolean
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          type='button'
          variant='outline'
          size='icon'
          className='size-11 lg:size-8'
          aria-label={label}
          {...props}
        >
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}

export function UserUsage() {
  const timeZone = useSiteTimezone()
  return <UserUsageContent key={timeZone} timeZone={timeZone} />
}
function UserUsageContent({ timeZone }: { timeZone: string }) {
  const format = useUsageFormat()
  const { t } = useTranslation()
  const tr = (key: string) => t(`liveUsage.${key}`)
  const sessionId = useIdentitySession((state) => state.session?.id)
  const [range, setRange] = useState<Range>('today')
  const [filter, setFilter] = useState<CustomerUsageFilter>(() =>
    windowFor('today', Date.now(), timeZone)
  )
  const hourly = range === 'today' || range === '24h'
  const [cursors, setCursors] = useState<string[]>([])
  const [limit, setLimit] = useState(50)
  const [columnVisibility, setColumnVisibility] = useState<VisibilityState>(
    () => {
      const defaults = {
        reasoning_effort: false,
        endpoint: false,
        ip: false,
        group_name: false,
        billing_unit: false,
        user_agent: false,
        operation: false,
        funding: false,
      }
      try {
        const saved = JSON.parse(
          localStorage.getItem('customer-usage-columns') ?? '{}'
        )
        return {
          ...defaults,
          ...Object.fromEntries(
            Object.entries(saved).filter(([, v]) => typeof v === 'boolean')
          ),
        }
      } catch {
        return defaults
      }
    }
  )
  useEffect(() => {
    try {
      localStorage.setItem(
        'customer-usage-columns',
        JSON.stringify(columnVisibility)
      )
    } catch {
      /* Storage may be disabled. */
    }
  }, [columnVisibility])
  const choices = useQuery({
    queryKey: ['customer-usage-options', sessionId, filter.from, filter.to],
    queryFn: ({ signal }) => getUsageOptions(filter.from, filter.to, signal),
    enabled: !!sessionId,
    retry: false,
  })
  const cursor = cursors.at(-1)
  const list = useQuery({
    queryKey: ['customer-usage', sessionId, filter, cursor, limit],
    queryFn: ({ signal }) => listCustomerUsage(filter, cursor, limit, signal),
    enabled: !!sessionId,
    retry: false,
  })
  const summary = useQuery({
    queryKey: ['customer-usage-summary', sessionId, filter],
    queryFn: ({ signal }) => getCustomerUsageSummary(filter, signal),
    enabled: !!sessionId,
    retry: false,
  })
  const trend = useQuery({
    queryKey: ['customer-usage-trend', sessionId, filter, hourly],
    queryFn: ({ signal }) =>
      getCustomerUsageTrend(filter, signal, hourly ? 'hour' : 'day'),
    enabled: !!sessionId,
    retry: false,
  })
  const route = getRouteApi('/_authenticated/user/usage')
  const { request } = route.useSearch()
  const navigate = route.useNavigate()
  const openRequest = (id?: string) =>
    void navigate({ search: (prev) => ({ ...prev, request: id }) })
  const columns = useUsageColumns(openRequest)
  const exportCsv = useMutation({
    mutationFn: (command: { filter: CustomerUsageFilter; owner: string }) =>
      exportCustomerUsage(command.filter),
    onSuccess: (blob, command) => {
      if (useIdentitySession.getState().session?.id !== command.owner) return
      downloadBlob(`usage-${command.filter.from.slice(0, 10)}.csv`, blob)
    },
    onError: (error, command) => {
      if (useIdentitySession.getState().session?.id === command.owner)
        toast.error(error.message, { id: 'usage-export' })
    },
  })
  const updateFilter = (next: CustomerUsageFilter) => {
    setFilter(next)
    setCursors([])
  }
  const resetFilters = () => updateFilter(windowFor(range, Date.now(), timeZone))
  const refresh = () => {
    const next = { ...filter, ...windowFor(range, Date.now(), timeZone) }
    updateFilter(next)
  }
  const error = list.error ?? choices.error ?? summary.error ?? trend.error
  const busy = list.isFetching || summary.isFetching || trend.isFetching
  const options = choices.data
  const labels = (values: string[]) =>
    values.map((id) => ({ id, name: tr('values.' + id) }))
  const primaryFields = [
    ['api_key_id', 'key', options?.keys ?? []],
    [
      'public_model_id',
      'model',
      (options?.models ?? []).map((id) => ({ id, name: id })),
    ],
    ['group_id', 'group_name', options?.groups ?? []],
    [
      'outcome',
      'outcome',
      outcomes.map((id) => ({ id, name: tr('outcomes.' + id) })),
    ],
  ] as const
  const secondaryFields = [
    ['transport', 'transport', labels(['http_json', 'http_sse', 'websocket'])],
    ['compact', 'requestCategory', labels(['true', 'false'])],
    ['funding', 'funding', labels(['wallet', 'subscription'])],
    [
      'billing_unit',
      'billing_unit',
      labels([
        'per_1m_tokens',
        'per_request',
        'per_call',
        'per_image',
        'per_audio_second',
        'mixed',
      ]),
    ],
  ] as const
  const facets = [...primaryFields, ...secondaryFields].map(([key, label, items]) => ({
    key,
    columnId: filterColumnId(key),
    title: tr(label),
    selectionMode: 'single' as const,
    options: items.map(({ id, name }) => ({ value: id, label: name })),
  }))
  const primaryFacets = facets.slice(0, primaryFields.length)
  const secondaryFacets = facets.slice(primaryFields.length)
  const secondaryCount = secondaryFacets.filter(({ key }) => filter[key]).length
  const {
    api_key_id,
    public_model_id,
    group_id,
    transport,
    compact,
    outcome,
    funding,
    billing_unit,
  } = filter
  const columnFilters = useMemo(
    () =>
      Object.entries({
        api_key_id,
        public_model_id,
        group_id,
        transport,
        compact,
        outcome,
        funding,
        billing_unit,
      }).flatMap(([key, value]) =>
        value ? [{ id: filterColumnId(key), value: [value] }] : []
      ),
    [
      api_key_id,
      public_model_id,
      group_id,
      transport,
      compact,
      outcome,
      funding,
      billing_unit,
    ]
  )
  const sort = filter.sort ?? defaultSort
  const sorting = useMemo<SortingState>(
    () => [
      {
        id: sort.startsWith('time') ? 'started_at' : 'public_model_id',
        desc: sort.endsWith('_desc'),
      },
    ],
    [sort]
  )
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: list.data?.items ?? [],
    columns,
    getRowId: (row) => row.request_id,
    defaultColumn: { enableSorting: false },
    state: { columnVisibility: { ...columnVisibility, compact: false }, columnFilters, sorting },
    onColumnVisibilityChange: setColumnVisibility,
    onColumnFiltersChange: (change) => {
      const next = functionalUpdate(change, columnFilters)
      updateFilter({
        from: filter.from,
        to: filter.to,
        sort: filter.sort,
        ...Object.fromEntries(facets.map(({ key, columnId }) => [
          key,
          (next.find(({ id }) => id === columnId)?.value as string[] | undefined)?.[0],
        ])),
      })
    },
    onSortingChange: (change) => {
      const next = functionalUpdate(change, sorting)[0]
      const field = next?.id === 'public_model_id' ? 'model' : 'time'
      updateFilter({ ...filter, sort: next ? field + (next.desc ? '_desc' : '_asc') : undefined })
    },
    getCoreRowModel: getCoreRowModel(),
    manualFiltering: true,
    manualPagination: true,
    manualSorting: true,
    enableMultiSort: false,
  })
  return (
    <Main id='content' className='@container/usage min-w-0 gap-3 pt-3 [&>[data-slot=page-heading]]:pb-3'>
      <div
        data-slot='page-heading'
        className='flex flex-wrap items-center justify-between gap-3'
      >
        <h1 className='text-2xl font-semibold'>{t('userWorkspace.usage')}</h1>
        <div className='ms-auto flex flex-wrap items-center gap-2'>
          <Select
            value={range}
            onValueChange={(value) => {
              const next = value as Range
              setRange(next)
              updateFilter({ ...filter, ...windowFor(next, Date.now(), timeZone) })
            }}
          >
            <SelectTrigger
              size='sm'
              aria-label={tr('range')}
              className='h-11 w-auto lg:h-8 lg:w-36'
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {ranges.map((value) => (
                <SelectItem key={value} value={value}>
                  {t(`dashboard.ranges.${value}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Action label={tr('refresh')} disabled={busy} onClick={refresh}>
            <RefreshCw />
          </Action>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button
                variant='outline'
                size='icon-sm'
                className='max-lg:size-11'
                aria-label={t('common.actions')}
              >
                <Ellipsis />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align='end'>
              {sort !== defaultSort && columnFilters.length === 0 && (
                <DropdownMenuItem onSelect={resetFilters}>
                  <RotateCcw />
                  {tr('reset')}
                </DropdownMenuItem>
              )}
              <DropdownMenuItem
                disabled={!sessionId || exportCsv.isPending}
                onSelect={() => sessionId && exportCsv.mutate({ filter, owner: sessionId })}
              >
                <Download />
                {tr(exportCsv.isPending ? 'exporting' : 'export')}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>
      <UsageSummaryCards summary={summary.data} loading={summary.isPending} />
      {error && <QueryState error={error} retry={refresh} busy={busy} />}
      {trend.isPending ? (
        <div role='status' aria-label={tr('loading')} className='rounded-xl border bg-card p-4'>
          <Skeleton className='mb-2 h-5 w-28' />
          <Skeleton className='h-56 sm:h-44' />
        </div>
      ) : trend.data ? (
        <UsageTrend items={trend.data} filter={filter} hourly={hourly} />
      ) : null}
      <DataTableFrame
        table={table}
        label={t('userWorkspace.usage')}
        columnSizing='content'
        viewportTestId='usage-viewport'
        viewportClassName='lg:max-h-[640px]'
        facetedFilters={primaryFacets}
        onResetFilters={resetFilters}
        loading={list.isPending}
        error={list.isError}
        empty={tr('empty')}
        toolbarLeading={
          <UsageLookup id={request} owner={sessionId} openRequest={openRequest} />
        }
        toolbarFilterActions={
          <Popover>
            <PopoverTrigger asChild>
              <Button type='button' variant='outline' size='sm' className='border-dashed'>
                <SlidersHorizontal aria-hidden='true' />
                {t('monitoring.systemLogs.advancedFilters')}
                {secondaryCount > 0 && (
                  <Badge variant='secondary' className='rounded-sm px-1 font-normal'>
                    {secondaryCount}
                  </Badge>
                )}
              </Button>
            </PopoverTrigger>
            <PopoverContent align='start' className='grid gap-2 p-3'>
              {secondaryFacets.map(({ key, columnId, title, options }) => (
                <Select
                  key={key}
                  value={filter[key] ?? ''}
                  onValueChange={(value) =>
                    table.getColumn(columnId)?.setFilterValue(
                      value === 'all' ? undefined : [value]
                    )
                  }
                >
                  <SelectTrigger aria-label={title} size='sm' className='w-full'>
                    <SelectValue placeholder={title} />
                  </SelectTrigger>
                  <SelectContent>
                    {filter[key] && (
                      <SelectItem value='all'>{t('data_table.clear_filters')}</SelectItem>
                    )}
                    {options.map(({ value, label }) => (
                      <SelectItem key={value} value={value}>{label}</SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              ))}
            </PopoverContent>
          </Popover>
        }
        mobile={(row) => (
          <MobileRequest record={row} date={format.date(row.started_at)} onOpen={() => openRequest(row.request_id)} />
        )}
        pagination={
          <CursorPagination
            cursors={cursors}
            nextCursor={list.data?.next_cursor}
            onCursorsChange={setCursors}
            pageSize={limit}
            pageSizeOptions={[10, 25, 50, 100]}
            onPageSizeChange={setLimit}
            disabled={list.isPending}
          />
        }
      />
    </Main>
  )
}
