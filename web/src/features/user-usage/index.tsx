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
  ChartNoAxesCombined,
  ChevronLeft,
  ChevronRight,
  Download,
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
import { useIdentitySession } from '@/stores/identity-session'
import { calendarDate, calendarDayStart } from '@/lib/calendar'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { Button } from '@/components/ui/button'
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
import { DataTableViewOptions } from '@/components/data-table/view-options'
import { Main } from '@/components/layout/main'
import { RequestErrorToast } from '@/components/request-error-toast'
import { useUsageColumns } from './columns'
import { UsageSummaryCards } from './summary-cards'
import { UsageTrend } from './trend'
import { UsageLookup } from './usage-lookup'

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
  'aria-pressed'?: boolean
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          type='button'
          variant='outline'
          size='icon'
          className='size-8'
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
  const { t } = useTranslation()
  const tr = (key: string) => t(`liveUsage.${key}`)
  const sessionId = useIdentitySession((state) => state.session?.id)
  const [range, setRange] = useState<Range>('today')
  const [filter, setFilter] = useState<CustomerUsageFilter>(() =>
    windowFor('today', Date.now(), timeZone)
  )
  const hourly = range === 'today' || range === '24h'
  const [cursors, setCursors] = useState<(string | undefined)[]>([undefined])
  const [limit, setLimit] = useState(50)
  const [showTrend, setShowTrend] = useState(true)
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
    enabled: !!sessionId && showTrend,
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
      const url = URL.createObjectURL(blob)
      const anchor = document.createElement('a')
      anchor.href = url
      anchor.download = `usage-${command.filter.from.slice(0, 10)}.csv`
      document.body.append(anchor)
      anchor.click()
      anchor.remove()
      setTimeout(() => URL.revokeObjectURL(url), 1000)
    },
    onError: (error, command) => {
      if (useIdentitySession.getState().session?.id === command.owner)
        toast.error(error.message, { id: 'usage-export' })
    },
  })
  const updateFilter = (next: CustomerUsageFilter) => {
    setFilter(next)
    setCursors([undefined])
  }
  const refresh = () => {
    const next = { ...filter, ...windowFor(range, Date.now(), timeZone) }
    updateFilter(next)
  }
  const error =
    list.error ??
    choices.error ??
    summary.error ??
    (showTrend ? trend.error : null)
  const busy =
    list.isFetching || summary.isFetching || (showTrend && trend.isFetching)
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
  return (
    <Main id='content' className='@container/usage min-w-0'>
      <div
        data-slot='page-heading'
        className='flex flex-wrap items-center justify-between gap-3'
      >
        <h1 className='text-2xl font-semibold'>{t('userWorkspace.usage')}</h1>
        <div className='flex flex-wrap items-center gap-2'>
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
            <SelectTrigger size='sm' aria-label={tr('range')} className='h-8 w-36'>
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
          <Action
            label={tr('trend')}
            aria-pressed={showTrend}
            onClick={() => setShowTrend((shown) => !shown)}
          >
            <ChartNoAxesCombined className='size-4' />
          </Action>
        </div>
      </div>
      <UsageSummaryCards summary={summary.data} />
      {error && <RequestErrorToast message={error.message} retry={refresh} />}
      {showTrend &&
        (trend.isPending ? (
          <div
            role='status'
            className='flex h-48 items-center justify-center text-sm text-muted-foreground'
          >
            {tr('loading')}
          </div>
        ) : trend.data ? (
          <UsageTrend items={trend.data} filter={filter} hourly={hourly} />
        ) : null)}
      <div className='min-w-0 space-y-4'>
        <section
          aria-label={tr('filters')}
          className='flex flex-wrap items-end gap-3 rounded-xl border bg-card p-4'
        >
          {fields.map(([key, label, items]) => (
            <div key={key} className='grid min-w-36 flex-1 gap-1.5'>
              <label
                htmlFor={'usage-filter-' + key}
                className='text-xs font-medium'
              >
                {tr(label)}
              </label>
              <select
                id={'usage-filter-' + key}
                value={filter[key] ?? ''}
                className='h-9 w-full rounded-md border bg-background px-2 text-sm'
                onChange={(e) =>
                  updateFilter({
                    ...filter,
                    [key]: e.target.value || undefined,
                  })
                }
              >
                <option value=''>{tr('all')}</option>
                {items.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.name}
                  </option>
                ))}
              </select>
            </div>
          ))}
          <div className='ms-auto flex flex-wrap items-center gap-2'>
            <Button
              variant='outline'
              size='sm'
              disabled={busy}
              onClick={refresh}
            >
              <RefreshCw />
              {tr('refresh')}
            </Button>
            <Button
              variant='outline'
              size='sm'
              onClick={() =>
                updateFilter(windowFor(range, Date.now(), timeZone))
              }
            >
              {tr('reset')}
            </Button>
            <DataTableViewOptions table={table} showOnMobile />
            <Button
              size='sm'
              disabled={!sessionId || exportCsv.isPending}
              onClick={() =>
                sessionId && exportCsv.mutate({ filter, owner: sessionId })
              }
            >
              <Download />
              {tr(exportCsv.isPending ? 'exporting' : 'export')}
            </Button>
          </div>
        </section>
        <UsageLookup id={request} owner={sessionId} openRequest={openRequest} />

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
              ) : (
                <TableRow>
                  <TableCell colSpan={table.getVisibleLeafColumns().length}>
                    <div
                      role='status'
                      className='sticky left-0 flex h-32 w-[calc(100cqw-2rem)] items-center justify-center text-sm text-muted-foreground'
                    >
                      {list.isPending
                        ? tr('loading')
                        : list.isError
                          ? tr('unavailable')
                          : tr('empty')}
                    </div>
                  </TableCell>
                </TableRow>
              )}
            </TableBody>
          </Table>
        </div>
        <div className='flex flex-wrap items-center justify-between gap-3'>
          <span className='text-sm text-muted-foreground'>
            {t('liveUsage.pageRows', { count: list.data?.items.length ?? 0 })}
          </span>
          <div className='flex flex-wrap items-center gap-2'>
            <Select
              value={String(limit)}
              onValueChange={(value) => {
                setLimit(Number(value))
                setCursors([undefined])
              }}
            >
              <SelectTrigger size='sm' aria-label={tr('pageSize')} className='h-8 w-20'>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {[10, 25, 50, 100].map((value) => (
                  <SelectItem key={value} value={String(value)}>
                    {value}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              type='button'
              variant='outline'
              size='sm'
              disabled={cursors.length < 2 || list.isFetching}
              onClick={() => setCursors((previous) => previous.slice(0, -1))}
            >
              <ChevronLeft className='size-4' />
              {tr('previous')}
            </Button>
            <Button
              type='button'
              variant='outline'
              size='sm'
              disabled={!list.data?.next_cursor || list.isFetching}
              onClick={() =>
                setCursors((previous) => [
                  ...previous.slice(-63),
                  list.data?.next_cursor ?? undefined,
                ])
              }
            >
              {tr('next')}
              <ChevronRight className='size-4' />
            </Button>
          </div>
        </div>
      </div>
    </Main>
  )
}
