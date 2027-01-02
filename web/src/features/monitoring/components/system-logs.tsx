import { memo, useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  type ColumnDef,
  type ColumnFiltersState,
  type PaginationState,
  functionalUpdate,
  getCoreRowModel,
  useReactTable,
} from '@tanstack/react-table'
import { RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { monitoringApi, type SystemLog } from '@/api/monitoring'
import { useRecordFormat } from '@/hooks/use-record-format'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { DataTableFrame } from '@/components/data-table'
import { QueryState } from '@/components/query-state'
import { LogControls } from './log-controls'
import { logMessage } from './log-message'

const timeRanges = {
  '15m': { ms: 15 * 60 * 1000, label: 'last15Minutes' },
  '1h': { ms: 60 * 60 * 1000, label: 'lastHour' },
  '6h': { ms: 6 * 60 * 60 * 1000, label: 'last6Hours' },
  '24h': { ms: 24 * 60 * 60 * 1000, label: 'lastDay' },
  '7d': { ms: 7 * 24 * 60 * 60 * 1000, label: 'last7Days' },
}

type LogTimeRange = keyof typeof timeRanges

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

const emptyLogs: SystemLog[] = []

export const SystemLogs = memo(function SystemLogs({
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
  const [columnFilters, setColumnFilters] = useState<ColumnFiltersState>([])
  const [pagination, setPagination] = useState<PaginationState>({
    pageIndex: 0,
    pageSize: 10,
  })
  const level = (
    columnFilters.find(({ id }) => id === 'level')?.value as string[] | undefined
  )?.[0]
  const timeRange = (
    columnFilters.find(({ id }) => id === 'timeRange')?.value as
      | LogTimeRange[]
      | undefined
  )?.[0]

  const query = useMemo(() => {
    const q = new URLSearchParams()
    if (timeRange) {
      const now = Date.now()
      q.set('from', new Date(now - timeRanges[timeRange].ms).toISOString())
      q.set('to', new Date(now).toISOString())
    } else {
      q.set('from', params.get('startTime')!)
      q.set('to', params.get('endTime')!)
    }
    for (const name of ['provider', 'groupId']) {
      const value = params.get(name)
      if (value) q.set(name, value)
    }
    if (level) q.set('level', level)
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

  const columns = useMemo<ColumnDef<SystemLog>[]>(
    () => [
      {
        id: 'occurredAt',
        header: t('monitoring.systemLogs.table.time'),
        cell: ({ row }) => (
          <span className='font-mono text-xs whitespace-nowrap text-muted-foreground tabular-nums'>
            {format.date(row.original.occurredAt)}
          </span>
        ),
      },
      {
        id: 'component',
        header: t('monitoring.systemLogs.fields.component'),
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
        header: t('monitoring.systemLogs.level'),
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
        header: t('monitoring.systemLogs.table.details'),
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
      { id: 'timeRange', enableHiding: false },
    ],
    [format, t]
  )

  const resetPage = () =>
    setPagination((current) => ({ ...current, pageIndex: 0 }))

  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: logs.data?.items ?? emptyLogs,
    columns,
    getRowId: (row) => row.id,
    getCoreRowModel: getCoreRowModel(),
    manualPagination: true,
    manualFiltering: true,
    enableSorting: false,
    rowCount: logs.data?.total ?? 0,
    initialState: { columnVisibility: { timeRange: false } },
    state: { pagination, columnFilters, globalFilter: search },
    onGlobalFilterChange: (update) => {
      setSearch((current) =>
        functionalUpdate<string>(update, current).slice(0, 200)
      )
      resetPage()
    },
    onColumnFiltersChange: (update) => {
      setColumnFilters(update)
      resetPage()
    },
    onPaginationChange: (update) =>
      setPagination((current) => {
        const next = typeof update === 'function' ? update(current) : update
        return next.pageSize === current.pageSize
          ? next
          : { ...next, pageIndex: 0 }
      }),
  })

  return (
    <section
      data-testid='system-logs'
      aria-labelledby='system-logs-title'
      className='min-w-0 space-y-4 rounded-xl border border-border/70 bg-card p-4 shadow-xs sm:p-5'
    >
      <h2 id='system-logs-title' className='text-sm font-semibold'>{tr('title')}</h2>
      <DataTableFrame
        table={table}
        label={tr('title')}
        columnSizing='content'
        loading={logs.isPending}
        error={logs.isError && <QueryState error={logs.error} retry={logs.refetch} busy={logs.isFetching} />}
        searchPlaceholder={tr('searchPlaceholder')}
        facetedFilters={[
          {
            columnId: 'level',
            title: tr('level'),
            selectionMode: 'single',
            options: ['DEBUG', 'INFO', 'WARN', 'ERROR'].map((value) => ({
              value,
              label: value,
            })),
          },
          {
            columnId: 'timeRange',
            title: tr('table.time'),
            selectionMode: 'single',
            options: Object.entries(timeRanges).map(([value, { label }]) => ({
              value,
              label: tr(label),
            })),
          },
        ]}
        toolbarActions={
          <>
            <Button
              variant='outline'
              size='icon'
              className='size-9'
              aria-label={t('adminObservability.refresh')}
              disabled={logs.isFetching || !enabled}
              onClick={() => void logs.refetch()}
            >
              <RefreshCw
                className={`size-3.5 ${logs.isFetching ? 'animate-spin' : ''}`}
              />
            </Button>
            <LogControls owner={owner} refresh={() => void logs.refetch()} />
          </>
        }
        mobile={(row) => {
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
        }}
      />
    </section>
  )
})
