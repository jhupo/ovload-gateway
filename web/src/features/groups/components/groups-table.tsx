import { useEffect, useMemo, useState, type ReactNode } from 'react'
import {
  flexRender,
  type ColumnFiltersState,
  type OnChangeFn,
  type SortingState,
  type VisibilityState,
  getCoreRowModel,
  useReactTable,
} from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import type { AccountGroup } from '@/api/account-groups'
import { accountProviderLabel } from '@/lib/upstream-platforms'
import { useTableUrlState, type NavigateFn } from '@/hooks/use-table-url-state'
import {
  DataTableFrame,
  DataTablePagination,
} from '@/components/data-table'
import { RecordFields, RecordSummary } from '@/components/record-summary'
import { platformValues, visibilityValues, statusValues } from '../data/schema'
import { GroupActionsProvider, type GroupActionsOptions } from './group-actions'
import { useGroupsColumns } from './groups-columns'

export function GroupsTable({
  data,
  total,
  loading,
  loaded,
  error,
  search,
  navigate,
  sorting,
  onSortingChange,
  ...actions
}: GroupActionsOptions & {
  data: AccountGroup[]
  total: number
  loading: boolean
  loaded: boolean
  error?: ReactNode
  search: Record<string, unknown>
  navigate: NavigateFn
  sorting: SortingState
  onSortingChange: OnChangeFn<SortingState>
}) {
  const { t } = useTranslation()
  const columns = useGroupsColumns()
  const [columnVisibility, setColumnVisibility] = useState<VisibilityState>({})
  const { pagination, onPaginationChange, ensurePageInRange } =
    useTableUrlState({
      search,
      navigate,
      pagination: { defaultPage: 1, defaultPageSize: 10 },
      globalFilter: { enabled: false },
    })
  const columnFilters = useMemo<ColumnFiltersState>(
    () => [
      ...(typeof search.query === 'string' && search.query
        ? [{ id: 'name', value: search.query }]
        : []),
      ...(['platform', 'visibility'] as const).flatMap((id) =>
        Array.isArray(search[id]) && search[id].length
          ? [{ id, value: search[id] }]
          : []
      ),
      ...(Array.isArray(search.status) && search.status.length
        ? [{ id: 'status', value: search.status }]
        : []),
    ],
    [search]
  )
  const onColumnFiltersChange: OnChangeFn<ColumnFiltersState> = (updater) => {
    const next =
      typeof updater === 'function' ? updater(columnFilters) : updater
    navigate({
      search: (previous) => ({
        ...previous,
        page: undefined,
        query: next.find((filter) => filter.id === 'name')?.value || undefined,
        platform: next.find((filter) => filter.id === 'platform')?.value,
        visibility: next.find((filter) => filter.id === 'visibility')?.value,
        status: next.find((filter) => filter.id === 'status')?.value,
      }),
    })
  }
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data,
    columns,
    getRowId: (row) => row.id,
    rowCount: total,
    manualPagination: true,
    manualFiltering: true,
    manualSorting: true,
    enableMultiSort: false,
    state: { pagination, columnFilters, sorting, columnVisibility },
    onPaginationChange,
    onColumnFiltersChange,
    onColumnVisibilityChange: setColumnVisibility,
    onSortingChange: (updater) => {
      onSortingChange(updater)
      onPaginationChange({ ...pagination, pageIndex: 0 })
    },
    getCoreRowModel: getCoreRowModel(),
  })
  useEffect(() => {
    if (loaded) ensurePageInRange(Math.max(1, table.getPageCount()))
  }, [loaded, table, ensurePageInRange])
  return (
    <GroupActionsProvider value={actions}>
      <DataTableFrame
        table={table}
        label={t('groups.title')}
        loading={loading}
        error={error}
        viewportClassName='@container'
        pagination={
          loaded ? (
            <DataTablePagination table={table} className='shrink-0' />
          ) : null
        }
        className='@container'
        testId='groups-directory'
        searchPlaceholder={t('groups.search')}
        searchKey='name'
        facetedFilters={[
          {
            columnId: 'platform',
            title: t('groups.platform'),
            options: platformValues.map((value) => ({
              value,
              label:
                value === 'all'
                  ? t('groups.all_platforms')
                  : accountProviderLabel(value),
            })),
          },
          {
            columnId: 'visibility',
            title: t('groups.type'),
            options: visibilityValues.map((value) => ({
              value,
              label: t(`groups.${value}`),
            })),
          },
          {
            columnId: 'status',
            title: t('groups.status'),
            options: statusValues.map((value) => ({
              value,
              label: t(`groups.${value}`),
            })),
          },
        ]}
        columnSizing='content'
        rowTestId='group-row'
        mobile={(group, row) => {
          const cells = row.getAllCells()
          const render = (id: string) => {
            const cell = cells.find((item) => item.column.id === id)
            return cell && flexRender(cell.column.columnDef.cell, cell.getContext())
          }
          return (
            <>
              <RecordSummary
                title={group.name}
                description={render('platform')}
                status={render('status')}
                action={render('actions')}
              />
              <div className='mt-2 flex flex-wrap justify-between gap-2 text-sm tabular-nums'>
                <span>{t('groups.rate')} {render('multiplier')}</span>
                <span>{t('groups.available')} {group.accountSummary.available} / {group.accountSummary.total}</span>
              </div>
              <RecordFields fields={[
                ...(group.description ? [[t('groups.description'), group.description] as const] : []),
                [t('groups.type'), render('visibility')],
                [t('groups.limited'), group.accountSummary.limited],
                [t('groups.capacity'), render('capacity')],
                [t('groups.usage'), render('usage')],
              ]} />
            </>
          )
        }}
      />
    </GroupActionsProvider>
  )
}
