import { RequestErrorToast } from '@/components/request-error-toast'
import {
  useEffect,
  useRef,
  useState,
  type ComponentProps,
  type ReactElement,
  type ReactNode,
  type Ref,
} from 'react'
import {
  type ColumnDef,
  type Row,
  type ColumnFiltersState,
  type SortingState,
  type Table as TanStackTable,
  type VisibilityState,
  getCoreRowModel,
  getFacetedRowModel,
  getFacetedUniqueValues,
  getFilteredRowModel,
  getPaginationRowModel,
  getSortedRowModel,
  useReactTable,
} from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { QueryState } from '@/components/query-state'
import { useIsMobile } from '@/hooks/use-mobile'
import { useColumnVisibility } from './use-column-visibility'
import { DataTablePagination } from './pagination'
import { DataTableRows } from './rows'
import type { ServerTableState, ServerFilters } from './server-state'
import { DataTableToolbar } from './toolbar'
import { DataTableToolbarLayout } from './toolbar-layout'
import { DataTableViewOptions } from './view-options'
import { TableViewport } from './viewport'

type FacetedFilters<T> = ComponentProps<typeof DataTableToolbar<T>>['filters']

type FrameLayoutProps<T> = {
  label?: string
  searchPlaceholder?: string
  searchKey?: string
  rowTestId?: string
  facetedFilters?: FacetedFilters<T>
  toolbar?: ReactNode
  toolbarLeading?: ReactNode
  toolbarFilterActions?: ReactNode
  toolbarActions?: ReactNode
  pagination?: ReactNode
  mobile?: (record: T, row: Row<T>) => ReactNode
  renderRows?: () => ReactNode
  columnSizing?: 'content' | 'fixed'
  loading?: boolean
  error?: ReactNode
  empty?: ReactNode
  viewportClassName?: string
  viewportTestId?: string
  className?: string
  testId?: string
  onResetFilters?: () => void
}

type ConfiguredTableProps<T> = FrameLayoutProps<T> & {
  frameRef?: Ref<HTMLDivElement>
  table: TanStackTable<T>
}

type ControlledFilters = {
  filterState?: ServerFilters
  onFilterChange?: (value: ServerFilters) => void
}

type TableDataSource<T> =
  | { kind: 'local'; searchText?: (record: T) => string }
  | ({ kind: 'page'; page: ServerTableState } & ControlledFilters)
  | {
      kind: 'cursor'
      pagination: ServerTableState['pagination']
      filterState: ServerFilters
      onFilterChange: (value: ServerFilters) => void
    }

type LocalTableProps<T> = FrameLayoutProps<T> & {
  data: T[]
  columns: ColumnDef<T>[]
  initialSorting?: SortingState
  initialVisibility?: VisibilityState
  collapseBelow?: Record<string, number>
  source?: TableDataSource<T>
}

type IdentifiedRow = { id: string | number }

export function DataTableFrame<T>(props: ConfiguredTableProps<T>): ReactElement
export function DataTableFrame<T extends IdentifiedRow>(
  props: LocalTableProps<T>
): ReactElement
export function DataTableFrame<T, TLocal extends IdentifiedRow>(
  props: ConfiguredTableProps<T> | LocalTableProps<TLocal>
) {
  return 'table' in props ? (
    <TableFrameLayout {...props} />
  ) : (
    <LocalTableFrame {...props} />
  )
}

function LocalTableFrame<T extends IdentifiedRow>({
  data,
  columns,
  initialSorting = [],
  initialVisibility = {},
  collapseBelow,
  source = { kind: 'local' },
  ...layout
}: LocalTableProps<T>) {
  const local = source.kind === 'local'
  const page = source.kind === 'page' ? source.page : undefined
  const pagination = source.kind === 'cursor' ? source.pagination : page?.pagination
  const filterState = local ? undefined : source.filterState
  const onFilterChange = local ? undefined : source.onFilterChange
  const [sorting, setSorting] = useState(initialSorting)
  const { columnVisibility, onColumnVisibilityChange, frameRef } = useColumnVisibility(initialVisibility, collapseBelow)
  const [localColumnFilters, setColumnFilters] = useState<ColumnFiltersState>(
    []
  )
  const [localGlobalFilter, setGlobalFilter] = useState('')
  const columnFilters = filterState?.columns ?? localColumnFilters
  const globalFilter = filterState?.search ?? localGlobalFilter
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data,
    columns,
    getRowId: (record) => String(record.id),
    manualPagination: !local,
    manualSorting: !local,
    manualFiltering: !local,
    enableSorting: source.kind !== 'cursor',
    rowCount: page?.total,
    ...(page ? { onPaginationChange: page.onPaginationChange } : {}),
    state: {
      sorting: page?.sorting ?? sorting,
      columnVisibility,
      columnFilters,
      globalFilter,
      ...(pagination ? { pagination } : {}),
    },
    onSortingChange: page?.onSortingChange ?? setSorting,
    onColumnVisibilityChange,
    onColumnFiltersChange: (change) => {
      const next = typeof change === 'function' ? change(columnFilters) : change
      setColumnFilters(next)
      onFilterChange?.({ search: globalFilter, columns: next })
    },
    onGlobalFilterChange: (change) => {
      const next = typeof change === 'function' ? change(globalFilter) : change
      setGlobalFilter(next)
      onFilterChange?.({ search: next, columns: columnFilters })
    },
    globalFilterFn: (row, _id, query: string) =>
      (source.kind === 'local' ? source.searchText?.(row.original) ?? '' : '')
        .toLowerCase()
        .includes(query.trim().toLowerCase()),
    getCoreRowModel: getCoreRowModel(),
    getFilteredRowModel: getFilteredRowModel(),
    getSortedRowModel: getSortedRowModel(),
    getPaginationRowModel: getPaginationRowModel(),
    getFacetedRowModel: local ? getFacetedRowModel() : undefined,
    getFacetedUniqueValues: local ? getFacetedUniqueValues() : undefined,
  })
  return (
    <TableFrameLayout
      {...layout}
      frameRef={frameRef}
      table={table}
      onResetFilters={onFilterChange
        ? () => onFilterChange({ search: '', columns: [] })
        : undefined}
    />
  )
}

function TableFrameLayout<T>({
  frameRef,
  table,
  label: labelProp,
  searchPlaceholder,
  searchKey,
  rowTestId,
  facetedFilters,
  toolbar,
  toolbarLeading,
  toolbarFilterActions,
  toolbarActions,
  pagination,
  mobile,
  renderRows,
  columnSizing = mobile ? 'fixed' : 'content',
  loading = false,
  error,
  empty,
  viewportClassName,
  viewportTestId,
  className,
  testId,
  onResetFilters,
}: ConfiguredTableProps<T>) {
  const { t } = useTranslation()
  const label = labelProp ?? t('common.dataTable')
  const compact = useIsMobile(1024)
  const scrollRef = useRef<HTMLDivElement>(null)
  const {
    pagination: { pageIndex, pageSize },
    sorting,
    columnFilters,
    globalFilter,
  } = table.getState()
  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 })
  }, [pageIndex, pageSize, sorting, columnFilters, globalFilter])
  const rows = table.getRowModel().rows
  const defaultToolbar =
    searchPlaceholder ||
    searchKey ||
    facetedFilters ||
    toolbarLeading ||
    toolbarFilterActions ||
    toolbarActions ? (
      <DataTableToolbar
        table={table}
        searchPlaceholder={searchPlaceholder ?? (searchKey ? undefined : false)}
        searchKey={searchKey}
        leading={toolbarLeading}
        filterActions={toolbarFilterActions}
        actions={toolbarActions}
        filters={facetedFilters}
        onResetFilters={onResetFilters}
      />
    ) : null
  const resolvedToolbar = mobile && (toolbar || !defaultToolbar) ? (
    <DataTableToolbarLayout actions={<DataTableViewOptions table={table} />}>
      {toolbar}
    </DataTableToolbarLayout>
  ) : (
    toolbar ?? defaultToolbar
  )
  const hasRows = rows.length > 0
  const emptyState = empty ?? t('data_table.no_results')
  const showEmpty = !hasRows && !loading && !error
  const statusClassName = 'sticky start-0 flex min-h-24 items-center justify-center p-4 text-sm sm:min-h-48 sm:p-6'
  const status = (
    <div className={cn(statusClassName, 'flex-1 text-muted-foreground')} role='status'>
      {emptyState}
    </div>
  )
  const showSkeleton = loading && !error && !hasRows
  const stateBody = renderRows ? renderRows() : mobile && compact ? (
    showSkeleton ? <QueryState /> : hasRows && (
      <div className='divide-y' role='list' aria-label={label}>
        {rows.map((row) => (
          <div key={row.id} role='listitem' data-testid={rowTestId} className='p-4'>
            {mobile(row.original, row)}
          </div>
        ))}
      </div>
    )
  ) : (
    <DataTableRows
      table={table}
      label={label}
      className={columnSizing === 'fixed' ? 'table-fixed' : 'min-w-[640px]'}
      stickyHeader={!!mobile}
      rowTestId={rowTestId}
      loading={showSkeleton}
      fixedColumnWidths={columnSizing === 'fixed'}
      headClassName={mobile ? 'h-11 px-4' : undefined}
      cellClassName={mobile ? 'px-4 py-3 whitespace-normal' : 'py-3'}
    />
  )

  return (
    <div
      className={cn('flex min-h-0 min-w-0 flex-1 flex-col gap-4', className)}
      ref={frameRef}
      data-testid={testId}
    >
      {resolvedToolbar}
      <TableViewport
        ref={scrollRef}
        data-testid={viewportTestId}
        className={cn('flex-none lg:flex-1', showEmpty && 'flex flex-col', viewportClassName)}
        aria-busy={loading}
      >
        {stateBody}
        {typeof error === 'string' ? <RequestErrorToast message={error} /> : error}
        {showEmpty && status}
      </TableViewport>
      {pagination !== undefined ? (
        pagination
      ) : (
        <DataTablePagination table={table} className='shrink-0' />
      )}
    </div>
  )
}
