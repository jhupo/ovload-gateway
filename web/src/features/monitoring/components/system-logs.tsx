import { useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  type ColumnDef,
  type PaginationState,
  getCoreRowModel,
  useReactTable,
} from '@tanstack/react-table'
import { RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { monitoringApi, type SystemLog } from '@/api/monitoring'
import { useRecordFormat } from '@/hooks/use-record-format'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectTrigger,
  SelectContent,
  SelectItem,
  SelectValue,
} from '@/components/ui/select'
import { DataTableRows } from '@/components/data-table/rows'
import { TableViewport } from '@/components/data-table/viewport'
import { DataTablePagination } from '@/components/data-table'
import { QueryState } from '@/components/query-state'
import { LogControls } from './log-controls'
import { logMessage } from './log-message'

type LogTimeRange = 'inherit' | '15m' | '1h' | '6h' | '24h' | '7d'

const rangeMs: Record<Exclude<LogTimeRange, 'inherit'>, number> = {
  '15m': 15 * 60 * 1000,
  '1h': 60 * 60 * 1000,
  '6h': 6 * 60 * 60 * 1000,
  '24h': 24 * 60 * 60 * 1000,
  '7d': 7 * 24 * 60 * 60 * 1000,
}

function formatLogInlineFields(row: SystemLog): string[] {
  const parts: string[] = []
  const entries = Object.entries(row.fields ?? {})
  for (const [key, value] of entries) {
    if (key === 'message' || value === null || value === undefined || value === '')
      continue
    const text =
      typeof value === 'string' ||
      typeof value === 'number' ||
      typeof value === 'boolean'
        ? String(value)
        : JSON.stringify(value)
    parts.push(`${key}=${text}`)
  }
  if (row.requestId && !('request_id' in (row.fields ?? {}))) {
    parts.push(`request_id=${row.requestId}`)
  }
  return parts
}

export function SystemLogs({
  owner,
  params,
  enabled,
}: {
  owner: string | undefined
  params: URLSearchParams
  enabled: boolean
}) {
  const { t } = useTranslation()
  const format = useRecordFormat()
  const tr = (key: string) => t(`monitoring.systemLogs.${key}`)
  const [search, setSearch] = useState('')
  const [level, setLevel] = useState('all')
  const [timeRange, setTimeRange] = useState<LogTimeRange>('inherit')
  const [pagination, setPagination] = useState<PaginationState>({
    pageIndex: 0,
    pageSize: 10,
  })

  const query = useMemo(() => {
    const q = new URLSearchParams()
    if (timeRange === 'inherit') {
      q.set('from', params.get('startTime')!)
      q.set('to', params.get('endTime')!)
    } else {
      const now = Date.now()
      q.set('from', new Date(now - rangeMs[timeRange]).toISOString())
      q.set('to', new Date(now).toISOString())
    }
    for (const name of ['provider', 'groupId']) {
      const value = params.get(name)
      if (value) q.set(name, value)
    }
    if (level !== 'all') q.set('level', level)
    q.set('page', String(pagination.pageIndex + 1))
    q.set('pageSize', String(pagination.pageSize))
    if (search.trim()) q.set('search', search.trim())
    return q
  }, [params, timeRange, level, pagination.pageIndex, pagination.pageSize, search])

  const logs = useQuery({
    queryKey: ['admin-observability', owner, 'system-logs', query.toString()],
    queryFn: ({ signal }) => monitoringApi.logs(query, signal),
    enabled,
    retry: false,
  })

  const levelVariant = (lvl: string) => {
    switch (lvl.toUpperCase()) {
      case 'ERROR':
        return 'destructive' as const
      case 'WARN':
        return 'warning' as const
      case 'INFO':
        return 'info' as const
      default:
        return 'neutral' as const
    }
  }

  const columns: ColumnDef<SystemLog>[] = [
    {
      id: 'occurredAt',
      header: tr('table.time'),
      cell: ({ row }) => (
        <span className='font-mono text-xs whitespace-nowrap text-muted-foreground tabular-nums'>
          {format.date(row.original.occurredAt)}
        </span>
      ),
    },
    {
      id: 'component',
      header: tr('fields.component'),
      accessorKey: 'component',
      cell: ({ row }) => (
        <span
          className='block max-w-44 truncate font-mono text-xs text-foreground'
          title={row.original.component}
        >
          {row.original.component}
        </span>
      ),
    },
    {
      id: 'level',
      header: tr('level'),
      accessorKey: 'level',
      cell: ({ row }) => (
        <Badge
          variant={levelVariant(row.original.level)}
          className='font-mono text-[11px]'
        >
          {row.original.level}
        </Badge>
      ),
    },
    {
      id: 'details',
      meta: { thClassName: 'w-full', tdClassName: 'whitespace-normal' },
      header: tr('table.details'),
      cell: ({ row }) => {
        const inlineFields = formatLogInlineFields(row.original)
        return (
          <div className='min-w-0 space-y-1 py-0.5 whitespace-normal'>
            <p className='text-xs leading-relaxed break-words text-foreground'>
              {logMessage(row.original.message)}
            </p>
            {inlineFields.length > 0 && (
              <p className='font-mono text-[11px] leading-relaxed break-all text-muted-foreground'>
                {inlineFields.join('  ')}
              </p>
            )}
          </div>
        )
      },
    },
  ]

  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: logs.data?.items ?? [],
    columns,
    getRowId: (row) => row.id,
    getCoreRowModel: getCoreRowModel(),
    manualPagination: true,
    manualFiltering: true,
    enableSorting: false,
    rowCount: logs.data?.total ?? 0,
    state: { pagination },
    onPaginationChange: (update) =>
      setPagination((current) => {
        const next = typeof update === 'function' ? update(current) : update
        return next.pageSize === current.pageSize
          ? next
          : { ...next, pageIndex: 0 }
      }),
  })

  const resetPage = () =>
    setPagination((current) => ({ ...current, pageIndex: 0 }))

  return (
    <section
      data-testid='system-logs'
      aria-labelledby='system-logs-title'
      className='min-w-0 space-y-4 rounded-xl border border-border/70 bg-card p-4 shadow-xs sm:p-5'
    >
      <div className='flex flex-wrap items-center justify-between gap-2'>
        {/* ai-design-check-ignore-next-line use-shared-looks -- Existing section-heading style; this project has no shared Heading component. */}
        <h2 id='system-logs-title' className='text-sm font-semibold'>
          {tr('title')}
        </h2>
        <div className='flex flex-wrap items-center gap-2'>
          <Button
            variant='outline'
            size='icon'
            className='size-8'
            aria-label={t('adminObservability.refresh')}
            disabled={logs.isFetching || !enabled}
            onClick={() => void logs.refetch()}
          >
            <RefreshCw
              className={`size-3.5 ${logs.isFetching ? 'animate-spin' : ''}`}
            />
          </Button>
          <LogControls owner={owner} refresh={() => void logs.refetch()} />
        </div>
      </div>

      <div className='flex flex-wrap items-center gap-2'>
        <Input
          className='h-9 w-44 text-xs sm:w-56'
          aria-label={tr('searchPlaceholder')}
          placeholder={tr('searchPlaceholder')}
          value={search}
          onChange={(e) => {
            setSearch(e.target.value.slice(0, 200))
            resetPage()
          }}
        />
        <Select
          value={level}
          onValueChange={(value) => {
            setLevel(value)
            resetPage()
          }}
        >
          <SelectTrigger
            aria-label={tr('level')}
            className='h-9 w-28 text-xs sm:w-32'
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value='all'>{tr('allLevels')}</SelectItem>
            {['DEBUG', 'INFO', 'WARN', 'ERROR'].map((value) => (
              <SelectItem value={value} key={value}>
                {value}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select
          value={timeRange}
          onValueChange={(value: LogTimeRange) => {
            setTimeRange(value)
            resetPage()
          }}
        >
          <SelectTrigger
            aria-label={tr('table.time')}
            className='h-9 min-w-36 max-w-full text-xs'
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value='inherit'>{tr('monitoringWindow')}</SelectItem>
            <SelectItem value='15m'>{tr('last15Minutes')}</SelectItem>
            <SelectItem value='1h'>{tr('lastHour')}</SelectItem>
            <SelectItem value='6h'>{tr('last6Hours')}</SelectItem>
            <SelectItem value='24h'>{tr('lastDay')}</SelectItem>
            <SelectItem value='7d'>{tr('last7Days')}</SelectItem>
          </SelectContent>
        </Select>
        {(search || level !== 'all' || timeRange !== 'inherit') && (
          <Button
            variant='ghost'
            className='col-span-2 h-9 text-xs sm:col-span-1 sm:w-auto'
            onClick={() => {
              setSearch('')
              setLevel('all')
              setTimeRange('inherit')
              resetPage()
            }}
          >
            {tr('reset')}
          </Button>
        )}
      </div>

      {logs.isError && (
        <QueryState error={logs.error} retry={logs.refetch} busy={logs.isFetching} />
      )}
      {logs.isPending && <QueryState />}
      {logs.data && (
        <>
          <TableViewport className='hidden md:block' aria-busy={logs.isFetching}>
            <DataTableRows
              table={table}
              label={tr('title')}
              headClassName='bg-muted/40 text-xs'
              cellClassName='py-2.5 align-top'
              empty={<p className='grid h-24 place-items-center text-muted-foreground'>{t('data_table.no_results')}</p>}
            />
          </TableViewport>
          <div className='space-y-2.5 md:hidden'>
            {logs.data.items.map((row) => {
              const inlineFields = formatLogInlineFields(row)
              return (
                <article
                  key={row.id}
                  className='space-y-1.5 rounded-lg border border-border/70 bg-muted/15 p-3'
                >
                  <div className='flex items-center justify-between gap-2'>
                    <div className='flex min-w-0 items-center gap-1.5'>
                      <Badge
                        variant={levelVariant(row.level)}
                        className='h-5 shrink-0 px-1.5 font-mono text-[10px]'
                      >
                        {row.level}
                      </Badge>
                      <span className='truncate font-mono text-[11px] text-muted-foreground'>
                        {row.component}
                      </span>
                    </div>
                    <span className='shrink-0 font-mono text-[11px] text-muted-foreground tabular-nums'>
                      {format.date(row.occurredAt)}
                    </span>
                  </div>
                  <p className='text-xs leading-relaxed font-medium break-words text-foreground'>
                    {logMessage(row.message)}
                  </p>
                  {inlineFields.length > 0 && (
                    <p className='font-mono text-[11px] leading-relaxed break-all text-muted-foreground'>
                      {inlineFields.join('  ')}
                    </p>
                  )}
                </article>
              )
            })}
            {!logs.data.items.length && (
              <p className='py-6 text-center text-sm text-muted-foreground'>
                {t('data_table.no_results')}
              </p>
            )}
          </div>
          <DataTablePagination table={table} />
        </>
      )}
    </section>
  )
}
