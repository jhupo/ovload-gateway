import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import {
  type ColumnDef,
  type ColumnFiltersState,
  type SortingState,
  type VisibilityState,
  getCoreRowModel,
  getFilteredRowModel,
  getFacetedRowModel,
  getFacetedUniqueValues,
  getPaginationRowModel,
  getSortedRowModel,
  useReactTable,
} from '@tanstack/react-table'
import { useQuery } from '@tanstack/react-query'
import { FileText, KeyRound, ShieldCheck, UsersRound } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { useEngagement } from '@/hooks/use-engagement'
import { useSettingsGroups } from '@/hooks/use-settings-options'
import { featureSettingsQuery } from '@/api/workspace-settings'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { useWorkspaceVisibility } from '@/hooks/use-workspace-settings'
import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogCancel,
} from '@/components/ui/alert-dialog'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Skeleton } from '@/components/ui/skeleton'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import {
  DataTableColumnHeader,
  DataTablePagination,
  DataTableToolbar,
} from '@/components/data-table'
import { DataTableRows } from '@/components/data-table/rows'
import { TableViewport } from '@/components/data-table/viewport'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { MetricCard } from '@/components/metric-card'
import { QueryState } from '@/components/query-state'
import { filterAuditRecords, type AuditRecord } from './data'

const highest = (record: AuditRecord) =>
  record.risks.length
    ? Math.max(...record.risks.map((risk) => risk.score))
    : null

export function SecurityAudit() {
  const state = useEngagement<AuditRecord[]>('audit')
  const records = state.data ?? []
  const isInitialLoading = state.isPending && !state.data
  const groups = useSettingsGroups()
  const groupName = useCallback(
    (id: string) => groups.find((group) => group.id === id)?.name ?? '—',
    [groups]
  )
  const visibility = useWorkspaceVisibility()
  const owner = useIdentitySession(({ session }) => session?.id)
  useIdentitySession(({ grants }) => grants)
  const canReadSettings = !!owner && allows('security.settings.manage')
  const scope = useQuery({
    ...featureSettingsQuery(owner),
    enabled: canReadSettings,
    select: (document) => document.values.audit.shared.groupIds.length,
  })
  const { t, i18n } = useTranslation()
  const tr = useCallback(
    (key: string, values?: { count: number }) =>
      t('auditRecords.' + key, values),
    [t]
  )
  const [query, setQuery] = useState('')
  const [columnFilters, setColumnFilters] = useState<ColumnFiltersState>([])
  const [sorting, setSorting] = useState<SortingState>([])
  const [columnVisibility, setColumnVisibility] = useState<VisibilityState>({
    stage: false,
    group: false,
  })
  const [selected, setSelected] = useState<AuditRecord | null>(null)
  const [removing, setRemoving] = useState<AuditRecord | null>(null)
  const returnFocus = useRef<HTMLButtonElement | null>(null)
  const tableViewport = useRef<HTMLDivElement>(null)
  const toolbarRef = useRef<HTMLDivElement>(null)
  const visibleGroups = groups.filter((group) =>
    records.some((record) => record.groupId === group.id)
  )
  const date = useCallback(
    (value: string) =>
      new Intl.DateTimeFormat(i18n.language, {
        timeZone: 'Asia/Shanghai',
        year: 'numeric',
        month: '2-digit',
        day: '2-digit',
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
        hour12: false,
      }).format(new Date(value)),
    [i18n.language]
  )
  const score = useCallback(
    (value: number) =>
      new Intl.NumberFormat(i18n.language, {
        style: 'percent',
        maximumFractionDigits: 1,
      }).format(value),
    [i18n.language]
  )
  const resultBadge = useCallback(
    (record: AuditRecord) => (
      <Badge
        variant='secondary'
        className={
          record.result === 'pass'
            ? 'bg-badge-success text-badge-success-foreground'
            : record.result === 'flagged'
              ? 'bg-badge-warning text-badge-warning-foreground'
              : record.result === 'blocked' || record.result === 'error'
                ? 'bg-destructive/10 text-destructive'
                : ''
        }
      >
        {tr('results.' + record.result)}
      </Badge>
    ),
    [tr]
  )
  const open = useCallback((record: AuditRecord, button: HTMLButtonElement) => {
    returnFocus.current = button
    setSelected(record)
  }, [])
  const columns = useMemo<ColumnDef<AuditRecord>[]>(
    () => [
      {
        id: 'time',
        size: 160,
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={tr('time')} />
        ),
        meta: { label: tr('time') },
        enableSorting: true,
        accessorFn: (record) => record.at,
        enableHiding: false,
        cell: ({ row }) => {
          const record = row.original
          return (
            <div className='min-w-0 text-xs'>
              <Button
                variant='link'
                className='h-auto justify-start p-0 font-mono text-xs font-normal tabular-nums'
                onClick={(event) => open(record, event.currentTarget)}
                aria-label={tr('view') + ' ' + record.id}
              >
                {date(record.at)}
              </Button>
              <div className='mt-0.5 text-xs text-muted-foreground'>
                {tr('stages.' + record.stage)}
              </div>
            </div>
          )
        },
      },
      {
        id: 'identity',
        size: 175,
        header: tr('identity'),
        meta: { label: tr('identity') },
        enableSorting: false,
        accessorFn: (record) => record.user,
        cell: ({ row }) => {
          const record = row.original
          return (
            <div className='min-w-0 space-y-0.5 text-xs'>
              <div className='truncate font-medium'>{record.user}</div>
              <div className='truncate text-muted-foreground'>
                {record.email}
              </div>
              <div className='truncate text-muted-foreground'>
                {record.keyName}
              </div>
            </div>
          )
        },
      },
      {
        id: 'endpoint',
        size: 185,
        header: tr('endpoint'),
        meta: { label: tr('endpoint') },
        enableSorting: false,
        accessorFn: (record) => record.endpoint,
        cell: ({ row }) => {
          const record = row.original
          const group = groupName(record.groupId)
          return (
            <div className='min-w-0 space-y-0.5 text-xs'>
              <div className='truncate font-medium'>
                {record.model || '—'}
              </div>
              <div className='truncate font-mono text-muted-foreground'>
                {record.endpoint}
              </div>
              <div className='truncate text-muted-foreground'>{group}</div>
            </div>
          )
        },
      },
      {
        id: 'preview',
        size: 240,
        header: tr('preview'),
        meta: { label: tr('preview') },
        enableSorting: false,
        accessorFn: (record) => record.content || record.summary,
        cell: ({ row }) => {
          const record = row.original
          const text = record.content?.trim() || record.summary
          return (
            <button
              type='button'
              className='block w-full min-w-0 cursor-pointer truncate text-left text-xs text-foreground transition-colors hover:text-primary'
              title={text}
              onClick={(event) => open(record, event.currentTarget)}
            >
              {text || '—'}
            </button>
          )
        },
      },
      {
        id: 'result',
        size: 105,
        header: tr('result'),
        meta: { label: tr('result') },
        enableSorting: false,
        accessorFn: (record) => record.result,
        filterFn: (row, id, values: string[]) =>
          values.includes(row.getValue(id)),
        cell: ({ row }) => {
          const record = row.original
          return (
            <div className='min-w-0 space-y-1 text-xs'>
              <div>{resultBadge(record)}</div>
              <div className='truncate text-muted-foreground'>
                {tr('actions.' + record.action)}
              </div>
            </div>
          )
        },
      },
      {
        id: 'highestScore',
        size: 110,
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={tr('highestScore')} />
        ),
        meta: { label: tr('highestScore') },
        enableSorting: true,
        accessorFn: (record) => highest(record),
        cell: ({ row }) => {
          const record = row.original
          const peak = highest(record)
          return (
            <div className='min-w-0 space-y-0.5 text-xs tabular-nums'>
              <div className='font-medium'>
                {peak === null ? '—' : score(peak)}
              </div>
              <div className='text-muted-foreground'>{record.latencyMs}ms</div>
            </div>
          )
        },
      },
      {
        id: 'operations',
        size: 120,
        header: () => <span className='sr-only'>{tr('operations')}</span>,
        meta: { label: tr('operations'), rowActions: true },
        enableSorting: false,
        enableHiding: false,
        cell: ({ row }) => {
          const record = row.original
          return (
            <div className='flex items-center justify-end gap-0.5 text-xs'>
              <Button
                variant='ghost'
                size='sm'
                onClick={(event) => open(record, event.currentTarget)}
                aria-label={tr('details') + ' ' + record.id}
              >
                {tr('view')}
              </Button>
              <Button
                variant='ghost'
                size='sm'
                className='text-muted-foreground hover:text-destructive'
                onClick={(event) => {
                  returnFocus.current = event.currentTarget
                  setRemoving(record)
                }}
                aria-label={tr('delete') + ' ' + record.id}
              >
                {tr('delete')}
              </Button>
            </div>
          )
        },
      },
      {
        id: 'stage',
        accessorKey: 'stage',
        header: tr('stage'),
        enableHiding: false,
        enableSorting: false,
        filterFn: (row, id, values: string[]) =>
          values.includes(row.getValue(id)),
      },
      {
        id: 'group',
        header: tr('group'),
        enableHiding: false,
        enableSorting: false,
        accessorFn: (record) => record.groupId,
        filterFn: (row, id, values: string[]) =>
          values.includes(row.getValue(id)),
      },
    ],
    [date, open, resultBadge, score, tr, groupName]
  )
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: records,
    columns,
    getRowId: (record) => record.id,
    state: { sorting, columnVisibility, columnFilters, globalFilter: query },
    onSortingChange: setSorting,
    onColumnVisibilityChange: setColumnVisibility,
    onColumnFiltersChange: setColumnFilters,
    onGlobalFilterChange: setQuery,
    globalFilterFn: (row, _id, value: string) =>
      filterAuditRecords([row.original], {
        query: value,
        stage: 'all',
        result: 'all',
        group: 'all',
      }).length > 0,
    getCoreRowModel: getCoreRowModel(),
    getFilteredRowModel: getFilteredRowModel(),
    getFacetedRowModel: getFacetedRowModel(),
    getFacetedUniqueValues: getFacetedUniqueValues(),
    getSortedRowModel: getSortedRowModel(),
    getPaginationRowModel: getPaginationRowModel(),
  })
  const { pageIndex, pageSize } = table.getState().pagination
  const rows = table.getRowModel().rows
  const visibleColumns = table.getVisibleLeafColumns()
  useEffect(() => {
    tableViewport.current?.scrollTo({ top: 0 })
  }, [pageIndex, pageSize, sorting, columnFilters, query])
  useEffect(() => {
    const maxPage = Math.max(0, table.getPageCount() - 1)
    if (pageIndex > maxPage) table.setPageIndex(maxPage)
  }, [table, pageIndex])
  return (
    <>
      <Header fixed className='bg-background' />
      <Main id='content' fixed>
        <div
          data-slot='page-heading'
          className='flex flex-wrap items-center gap-3'
        >
          <h1 className='text-2xl font-semibold tracking-tight'>
            {t('sidebar.security_audit')}
          </h1>
        </div>
        <div className='flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto sm:gap-5 lg:overflow-hidden'>
          <dl className='grid shrink-0 grid-cols-2 gap-3 xl:grid-cols-4'>
            <MetricCard
              label={tr('runtime')}
              value={visibility.data
                ? tr(visibility.data.securityAudit ? 'enabled' : 'disabled')
                : visibility.isPending ? <Skeleton className='h-6 w-12' /> : '—'}
              icon={<ShieldCheck />}
            />
            <MetricCard
              label='API Key'
              value={isInitialLoading
                ? <Skeleton className='h-6 w-12' />
                : new Set(records.map((record) => record.keyId ?? record.keyName)).size}
              icon={<KeyRound />}
            />
            <MetricCard
              label={tr('scope')}
              value={canReadSettings && scope.isPending
                ? <Skeleton className='h-6 w-12' />
                : canReadSettings ? scope.data ?? '—' : '—'}
              icon={<UsersRound />}
            />
            <MetricCard
              label={tr('records')}
              value={isInitialLoading ? <Skeleton className='h-6 w-12' /> : records.length}
              icon={<FileText />}
            />
          </dl>
          {canReadSettings && scope.isError && (
            <QueryState error={scope.error} retry={scope.refetch} busy={scope.isFetching} />
          )}
          <section
            aria-labelledby='audit-records-title'
            className='flex min-h-0 flex-1 flex-col gap-3 sm:gap-4'
          >
            <h2
              id='audit-records-title'
              className='shrink-0 text-base font-semibold'
            >
              {tr('records')}
            </h2>
            <div ref={toolbarRef} className='shrink-0'>
              <DataTableToolbar
                table={table}
                searchPlaceholder={tr('search')}
                filters={[
                  {
                    columnId: 'stage',
                    title: tr('stage'),
                    options: ['input', 'output'].map((value) => ({
                      value,
                      label: tr('stages.' + value),
                    })),
                  },
                  {
                    columnId: 'result',
                    title: tr('result'),
                    options: ['pass', 'flagged', 'blocked', 'error'].map(
                      (value) => ({ value, label: tr('results.' + value) })
                    ),
                  },
                  {
                    columnId: 'group',
                    title: tr('group'),
                    options: visibleGroups.map((group) => ({
                      value: group.id,
                      label: group.name,
                    })),
                  },
                ]}
              />
            </div>
            <TableViewport
              ref={tableViewport}
              className='@container min-h-56 flex-none rounded-xl border-border/70 shadow-sm lg:min-h-0 lg:flex-1'
            >
              <div className='md:hidden'>
                {isInitialLoading ? (
                  <div className='space-y-3 p-3' role='status'>
                    <span className='sr-only'>{t('common.loading')}</span>
                    {Array.from({ length: 4 }, (_, index) => (
                      <Skeleton key={index} className='h-14 w-full' />
                    ))}
                  </div>
                ) : rows.length ? (
                  <ul aria-label={tr('records')} className='divide-y'>
                    {rows.map(({ original: record }) => (
                      <li key={record.id}>
                        <button
                          type='button'
                          className='grid min-h-11 w-full min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-3 px-3 py-2.5 text-start hover:bg-muted focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-ring'
                          aria-label={tr('view') + ' ' + record.id}
                          onClick={(event) => open(record, event.currentTarget)}
                        >
                          <span className='grid min-w-0 gap-1'>
                            <span className='truncate font-medium'>
                              {record.user || record.email || record.keyName || '—'}
                            </span>
                            <time dateTime={record.at} className='text-xs text-muted-foreground'>
                              {date(record.at)}
                            </time>
                          </span>
                          {resultBadge(record)}
                        </button>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className='p-4 text-sm text-muted-foreground'>
                    {t('data_table.no_results')}
                  </p>
                )}
              </div>
              <DataTableRows
                table={table}
                label={tr('records')}
                containerClassName='hidden md:block'
                className='table-fixed border-separate border-spacing-0'
                style={{ minWidth: visibleColumns.reduce((sum, column) => sum + column.getSize(), 0) }}
                fixedColumnWidths
                stickyHeader
                headClassName='border-b border-border/70 bg-card px-3.5'
                cellClassName='border-b border-border/60 bg-card px-3.5 py-2.5 transition-colors group-hover/row:bg-muted'
                rowClassName='border-0 hover:bg-muted'
                empty={
                  isInitialLoading ? (
                    <div role='status' className='divide-y'>
                      <span className='sr-only'>{t('common.loading')}</span>
                      {Array.from({ length: 5 }, (_, index) => (
                        <div key={index} className='flex' aria-hidden='true'>
                          {visibleColumns.map((column) => (
                            <div key={column.id} className='p-3.5' style={{ flexGrow: column.getSize(), flexBasis: 0 }}>
                              <Skeleton className='h-4 w-12' />
                            </div>
                          ))}
                        </div>
                      ))}
                    </div>
                  ) : (
                    <p className='sticky left-0 grid h-24 w-[100cqw] max-w-full place-items-center text-muted-foreground'>
                      {t('data_table.no_results')}
                    </p>
                  )
                }
              />
            </TableViewport>
            <DataTablePagination table={table} className='shrink-0' />
          </section>
        </div>
      </Main>
      <Dialog
        open={!!selected}
        onOpenChange={(open) => {
          if (!open) setSelected(null)
        }}
      >
        <DialogContent
          className='max-h-[85dvh] grid-cols-[minmax(0,1fr)] overflow-y-auto sm:max-w-3xl'
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            returnFocus.current?.focus()
          }}
        >
          <DialogHeader>
            <DialogTitle className='flex items-center gap-2'>
              {tr('details')}
            </DialogTitle>
            <DialogDescription className='sr-only'>
              {tr('details')}
            </DialogDescription>
          </DialogHeader>
          {selected && (
            <div className='min-w-0 space-y-5'>
              <div className='flex flex-wrap items-center gap-2'>
                {resultBadge(selected)}
                <span className='font-mono text-xs text-muted-foreground'>
                  {selected.id}
                </span>
              </div>
              <dl className='grid grid-cols-2 gap-x-4 gap-y-3 text-sm'>
                {(
                  [
                    ['time', date(selected.at)],
                    ['stage', tr('stages.' + selected.stage)],
                    ['user', selected.user],
                    ['email', selected.email],
                    ['keyName', selected.keyName],
                    ['group', groupName(selected.groupId)],
                    ['endpoint', selected.endpoint],
                    ['model', selected.model || '—'],
                    ['action', tr('actions.' + selected.action)],
                    ['latency', selected.latencyMs + 'ms'],
                  ] as const
                ).map(([key, value]) => (
                  <div key={key} className='min-w-0'>
                    <dt className='text-xs text-muted-foreground'>{tr(key)}</dt>
                    <dd className='mt-0.5 text-xs wrap-anywhere sm:text-sm'>
                      {value}
                    </dd>
                  </div>
                ))}
              </dl>
              <section
                className='space-y-2'
                aria-labelledby='audit-content-detail'
              >
                <h3 id='audit-content-detail' className='text-sm font-semibold'>
                  {tr('content')}
                </h3>
                {selected.content?.trim() ? (
                  <pre className='max-h-64 overflow-y-auto rounded-lg border bg-muted/40 p-3 font-mono text-xs break-words whitespace-pre-wrap'>
                    {selected.content}
                  </pre>
                ) : (
                  <div className='rounded-lg border border-dashed bg-muted/20 px-3 py-2.5 text-xs text-muted-foreground'>
                    {tr('noContent')}
                  </div>
                )}
              </section>
              <section
                className='space-y-3'
                aria-labelledby='audit-risk-detail'
              >
                <h3 id='audit-risk-detail' className='text-sm font-semibold'>
                  {tr('risks')}
                </h3>
                <div className='overflow-hidden rounded-lg border'>
                  <Table aria-label={tr('risks')}>
                    <TableHeader>
                      <TableRow>
                        <TableHead>{tr('category')}</TableHead>
                        <TableHead>{tr('score')}</TableHead>
                        <TableHead>{tr('threshold')}</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {selected.risks.map((risk) => (
                        <TableRow key={risk.name ?? risk.category}>
                          <TableCell>
                            {risk.name ??
                              (risk.category === 'keyword'
                                ? t('auditSettings.keywords')
                                : tr('categories.' + risk.category))}
                          </TableCell>
                          <TableCell className='tabular-nums'>
                            {score(risk.score)}
                          </TableCell>
                          <TableCell className='tabular-nums'>
                            {score(risk.threshold)}
                          </TableCell>
                        </TableRow>
                      ))}
                      {!selected.risks.length && (
                        <TableRow>
                          <TableCell
                            colSpan={3}
                            className='text-muted-foreground'
                          >
                            {tr('noRiskResult')}
                          </TableCell>
                        </TableRow>
                      )}
                    </TableBody>
                  </Table>
                </div>
              </section>
              <section
                className='space-y-2'
                aria-labelledby='audit-payload-detail'
              >
                <h3 id='audit-payload-detail' className='text-sm font-semibold'>
                  {tr('payload')}
                </h3>
                <pre className='rounded-lg border bg-muted/30 p-3 font-mono text-xs break-words whitespace-pre-wrap'>
                  {selected.summary}
                </pre>
              </section>
              <Button
                type='button'
                variant='outline'
                className='min-h-11 text-destructive md:hidden'
                onClick={() => setRemoving(selected)}
              >
                {tr('delete')}
              </Button>
            </div>
          )}
        </DialogContent>
      </Dialog>
      <AlertDialog
        open={!!removing}
        onOpenChange={(open) => {
          if (!open) setRemoving(null)
        }}
      >
        <AlertDialogContent
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            if (returnFocus.current?.isConnected) returnFocus.current.focus()
            else toolbarRef.current?.querySelector('input')?.focus()
          }}
        >
          <AlertDialogHeader>
            <AlertDialogTitle>{tr('deleteSample')}</AlertDialogTitle>
            <AlertDialogDescription className='sr-only'>
              {removing?.id}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <Button
              variant='destructive'
              disabled={state.busy}
              onClick={async () => {
                if (!removing) return
                try {
                  await state.execute({
                    op: 'delete_audit',
                    ids: [removing.id],
                  })
                  setRemoving(null)
                  setSelected(null)
                } catch {
                  /* The request hook displays the error. */
                }
              }}
            >
              {tr('delete')}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  )
}
