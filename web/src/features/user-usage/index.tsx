import { useEffect, useState, type ReactNode } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import {
  flexRender,
  getCoreRowModel,
  useReactTable,
  type VisibilityState,
} from '@tanstack/react-table'
import {
  Download,
  Ellipsis,
  RotateCcw,
  RefreshCw,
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
import { cn } from '@/lib/utils'
import { useIsMobile } from '@/hooks/use-mobile'
import { Skeleton } from '@/components/ui/skeleton'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { MobileRequest } from './request-summary'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle, SheetTrigger } from '@/components/ui/sheet'
import { QueryState } from '@/components/query-state'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { CursorPagination } from '@/components/data-table/pagination'
import { TableSkeletonRows } from '@/components/data-table/rows'
import { DataTableViewOptions } from '@/components/data-table/view-options'
import { Main } from '@/components/layout/main'
import { useUsageColumns } from './columns'
import { UsageSummaryCards } from './summary-cards'
import { UsageTrend } from './trend'
import { UsageLookup } from './usage-lookup'
import { useUsageFormat } from './format'

type Range = 'today' | '24h' | '7d' | '30d'
const ranges: Range[] = ['today', '24h', '7d', '30d']
const outcomes: UsageOutcome[] = [
  'running',
  'succeeded',
  'failed',
  'cancelled',
  'incomplete',
]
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
  const mobile = useIsMobile(1024)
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
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: list.data?.items ?? [],
    columns,
    getRowId: (row) => row.request_id,
    defaultColumn: { enableSorting: false },
    state: { columnVisibility },
    onColumnVisibilityChange: setColumnVisibility,
    getCoreRowModel: getCoreRowModel(),
    manualPagination: true,
  })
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
  const refresh = () => {
    const next = { ...filter, ...windowFor(range, Date.now(), timeZone) }
    updateFilter(next)
  }
  const error = list.error ?? choices.error ?? summary.error ?? trend.error
  const busy = list.isFetching || summary.isFetching || trend.isFetching
  const options = choices.data
  const labels = (values: string[]) =>
    values.map((id) => ({ id, name: tr('values.' + id) }))
  const fields = [
    ['api_key_id', 'key', options?.keys ?? []],
    [
      'public_model_id',
      'model',
      (options?.models ?? []).map((id) => ({ id, name: id })),
    ],
    ['group_id', 'group_name', options?.groups ?? []],
    ['transport', 'transport', labels(['http_json', 'http_sse', 'websocket'])],
    ['compact', 'requestCategory', labels(['true', 'false'])],
    [
      'outcome',
      'outcome',
      outcomes.map((id) => ({ id, name: tr('outcomes.' + id) })),
    ],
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
  const activeFilters = fields.filter(([key]) => !!filter[key]).length
  const filterFields = (itemsToShow: readonly (typeof fields)[number][], width?: string) => itemsToShow.map(([key, label, items]) => (
    <div key={key} className={cn('grid min-w-0 gap-1.5', width)}>
      <label htmlFor={`usage-filter-${key}`} className='text-sm font-medium'>{tr(label)}</label>
      <select id={`usage-filter-${key}`} value={filter[key] ?? ''} className='h-11 min-w-0 w-full rounded-md border bg-background px-2 text-base lg:h-9 lg:text-sm'
        onChange={(event) => updateFilter({ ...filter, [key]: event.target.value || undefined })}>
        <option value=''>{tr('all')}</option>
        {items.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
      </select>
    </div>
  ))
  return (
    <Main id='content' className='@container/usage min-w-0 gap-3 pt-3 [&>[data-slot=page-heading]]:pb-3'>
      <div
        data-slot='page-heading'
        className='flex flex-wrap items-center justify-between gap-3'
      >
        <h1 className='text-2xl font-semibold'>{t('userWorkspace.usage')}</h1>
        <Select
          value={range}
          onValueChange={(value) => {
            const next = value as Range
            setRange(next)
            updateFilter({
              ...filter,
              ...windowFor(next, Date.now(), timeZone),
            })
          }}
        >
          <SelectTrigger size='sm' aria-label={tr('range')} className='h-11 w-auto lg:h-8 lg:w-36'>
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
      <div className='min-w-0 space-y-3'>
        <section aria-label={tr('filters')} className='flex flex-wrap items-end gap-2'>
          <UsageLookup id={request} owner={sessionId} openRequest={openRequest} />
          {!mobile && filterFields(fields.slice(0, 2), 'w-40')}
          <Sheet>
            <SheetTrigger asChild>
              <Button variant='outline' className='min-h-11 lg:min-h-9'>
                {tr('filters')}
                {activeFilters > 0 && <Badge variant='secondary'>{activeFilters}</Badge>}
              </Button>
            </SheetTrigger>
            <SheetContent className='w-[min(100%,24rem)] overflow-y-auto'>
              <SheetHeader>
                <SheetTitle>{tr('filters')}</SheetTitle>
                <SheetDescription>{tr('filterDescription')}</SheetDescription>
              </SheetHeader>
              <div className='grid gap-4 px-4 pb-6'>
                {filterFields(mobile ? fields : fields.slice(2))}
                <Button variant='outline' className='min-h-11' onClick={() => updateFilter(windowFor(range, Date.now(), timeZone))}>
                  {tr('reset')}
                </Button>
              </div>
            </SheetContent>
          </Sheet>
          <div className='ms-auto flex items-center gap-2'>
            <Action label={tr('refresh')} disabled={busy} onClick={refresh}><RefreshCw /></Action>
            {!mobile && <DataTableViewOptions table={table} showOnMobile />}
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button variant='outline' size='icon-sm' className='max-lg:size-11' aria-label={t('common.actions')}>
                  <Ellipsis />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align='end'>
                <DropdownMenuItem onSelect={() => updateFilter(windowFor(range, Date.now(), timeZone))}>
                  <RotateCcw />{tr('reset')}
                </DropdownMenuItem>
                <DropdownMenuItem disabled={!sessionId || exportCsv.isPending}
                  onSelect={() => sessionId && exportCsv.mutate({ filter, owner: sessionId })}>
                  <Download />{tr(exportCsv.isPending ? 'exporting' : 'export')}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </section>

        {mobile ? (
          <ul className='divide-y rounded-lg border bg-card' aria-busy={list.isFetching}>
            {list.data?.items.map((row) => (
              <li key={row.request_id} className='p-3'>
                <MobileRequest record={row} date={format.date(row.started_at)} onOpen={() => openRequest(row.request_id)} />
              </li>
            ))}
            {list.isPending ? (
              <li><QueryState /></li>
            ) : !list.isError && !list.data?.items.length && (
              <li role='status' className='p-4 text-sm text-muted-foreground'>
                {tr('empty')}
              </li>
            )}
          </ul>
        ) : (
          <div
            className='@container max-h-[640px] overflow-auto rounded-lg border'
            aria-busy={list.isFetching}
            data-testid='usage-viewport'
          >
            <Table aria-label={t('userWorkspace.usage')} className='w-full'>
              <TableHeader className='sticky top-0 z-10 bg-background'>
                {table.getHeaderGroups().map((group) => (
                  <TableRow key={group.id}>
                    {group.headers.map((header) => (
                      <TableHead
                        key={header.id}
                        aria-sort={
                          header.column.id ===
                          ((filter.sort ?? 'time_desc').startsWith('time')
                            ? 'started_at'
                            : 'public_model_id')
                            ? (filter.sort ?? 'time_desc').endsWith('_asc')
                              ? 'ascending'
                              : 'descending'
                            : undefined
                        }
                      >
                        {['public_model_id', 'started_at'].includes(
                          header.column.id
                        )
                          ? (() => {
                              const key =
                                header.column.id === 'started_at'
                                  ? 'time'
                                  : 'model'
                              const sort = filter.sort ?? 'time_desc'
                              const current = sort.startsWith(key + '_')
                              return (
                                <button
                                  type='button'
                                  className='inline-flex items-center gap-1'
                                  onClick={() =>
                                    updateFilter({
                                      ...filter,
                                      sort:
                                        key +
                                        (current && sort.endsWith('_asc')
                                          ? '_desc'
                                          : '_asc'),
                                    })
                                  }
                                >
                                  {flexRender(
                                    header.column.columnDef.header,
                                    header.getContext()
                                  )}
                                  <span aria-hidden='true'>
                                    {current
                                      ? sort.endsWith('_asc')
                                        ? '↑'
                                        : '↓'
                                      : '↕'}
                                  </span>
                                </button>
                              )
                            })()
                          : flexRender(
                              header.column.columnDef.header,
                              header.getContext()
                            )}
                      </TableHead>
                    ))}
                  </TableRow>
                ))}
              </TableHeader>
              <TableBody>
                {table.getRowModel().rows.length ? (
                  table.getRowModel().rows.map((row) => (
                    <TableRow key={row.id}>
                      {row.getVisibleCells().map((cell) => (
                        <TableCell
                          key={cell.id}
                          className='py-3 whitespace-nowrap'
                        >
                          {flexRender(
                            cell.column.columnDef.cell,
                            cell.getContext()
                          )}
                        </TableCell>
                      ))}
                    </TableRow>
                  ))
                ) : list.isPending ? (
                  <TableSkeletonRows table={table} cellClassName='py-3' />
                ) : !list.isError && (
                  <TableRow>
                    <TableCell colSpan={table.getVisibleLeafColumns().length}>
                      <div
                        role='status'
                        className='sticky left-0 flex h-32 w-[calc(100cqw-2rem)] items-center justify-center text-sm text-muted-foreground'
                      >
                        {tr('empty')}
                      </div>
                    </TableCell>
                  </TableRow>
                )}
              </TableBody>
            </Table>
          </div>
        )}
        <CursorPagination
          cursors={cursors}
          nextCursor={list.data?.next_cursor}
          onCursorsChange={setCursors}
          pageSize={limit}
          pageSizeOptions={[10, 25, 50, 100]}
          onPageSizeChange={setLimit}
          disabled={list.isPending}
        />
      </div>
    </Main>
  )
}
