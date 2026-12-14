import type { CSSProperties, ReactNode } from 'react'
import { flexRender, type Table as TanStackTable } from '@tanstack/react-table'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { useTranslation } from 'react-i18next'
import { Skeleton } from '@/components/ui/skeleton'
import { cn } from '@/lib/utils'

export function TableSkeletonRows<T>({
  table,
  cellClassName,
}: {
  table: TanStackTable<T>
  cellClassName?: string
}) {
  const { t } = useTranslation()
  const columns = table.getVisibleLeafColumns()
  const count = Math.min(table.getState().pagination.pageSize, 5)
  return Array.from({ length: count }, (_, row) => (
    <TableRow key={row} aria-hidden={row > 0} className='hover:bg-transparent'>
      {columns.map((column, index) => {
        const meta = column.columnDef.meta
        return (
          <TableCell
            key={column.id}
            className={cn(cellClassName, meta?.className, meta?.tdClassName)}
            rowActions={meta?.rowActions}
          >
            {!row && !index && <span role='status' className='sr-only'>{t('data_table.loading')}</span>}
            <Skeleton
              className={cn(
                'my-1.5 h-4 max-w-36',
                row % 2 ? 'w-2/3' : 'w-4/5',
                column.id === 'select' && 'size-4',
                meta?.rowActions && 'ms-auto w-6'
              )}
            />
          </TableCell>
        )
      })}
    </TableRow>
  ))
}

export function DataTableRows<T>({
  table,
  label,
  className,
  style,
  containerClassName,
  stickyHeader,
  fixedColumnWidths,
  headClassName,
  cellClassName,
  rowClassName,
  rowTestId,
  loading = false,
  empty,
}: {
  table: TanStackTable<T>
  label: string
  className?: string
  style?: CSSProperties
  containerClassName?: string
  stickyHeader?: boolean
  fixedColumnWidths?: boolean
  headClassName?: string
  cellClassName?: string
  rowClassName?: string
  rowTestId?: string
  loading?: boolean
  empty?: ReactNode
}) {
  const rows = table.getRowModel().rows
  const totalWidth = fixedColumnWidths
    ? table.getVisibleLeafColumns().reduce((sum, column) => sum + column.getSize(), 0)
    : 0
  return (
    <Table aria-label={label} containerClassName={containerClassName} className={className} style={style}>
      <TableHeader className={stickyHeader ? 'sticky top-0 z-20 bg-card' : undefined}>
        {table.getHeaderGroups().map((group) => (
          <TableRow key={group.id}>
            {group.headers.map((header) => {
              const column = header.column
              const meta = column.columnDef.meta
              const sort = column.getIsSorted()
              const ariaSort = column.getCanSort()
                ? sort === 'asc'
                  ? 'ascending'
                  : sort === 'desc'
                    ? 'descending'
                    : 'none'
                : undefined
              return (
                <TableHead
                  key={header.id}
                  colSpan={header.colSpan}
                  aria-sort={ariaSort}
                  rowActions={meta?.rowActions}
                  style={totalWidth ? { width: `${(header.getSize() / totalWidth) * 100}%` } : undefined}
                  className={cn(
                    headClassName,
                    !fixedColumnWidths && meta?.rowActions && 'w-px',
                    meta?.className,
                    meta?.thClassName
                  )}
                >
                  {!header.isPlaceholder &&
                    flexRender(column.columnDef.header, header.getContext())}
                </TableHead>
              )
            })}
          </TableRow>
        ))}
      </TableHeader>
      <TableBody>
        {rows.map((row) => (
          <TableRow
            key={row.id}
            className={rowClassName}
            data-testid={rowTestId}
            data-state={row.getIsSelected() ? 'selected' : undefined}
          >
            {row.getVisibleCells().map((cell) => {
              const meta = cell.column.columnDef.meta
              return (
                <TableCell
                  key={cell.id}
                  rowActions={meta?.rowActions}
                  className={cn(
                    cellClassName,
                    meta?.className,
                    meta?.tdClassName
                  )}
                >
                  {flexRender(cell.column.columnDef.cell, cell.getContext())}
                </TableCell>
              )
            })}
          </TableRow>
        ))}
        {!rows.length && loading && (
          <TableSkeletonRows table={table} cellClassName={cellClassName} />
        )}
        {!rows.length && !loading && empty != null && (
          <TableRow>
            <TableCell colSpan={table.getVisibleLeafColumns().length} className='p-0'>
              {empty}
            </TableCell>
          </TableRow>
        )}
      </TableBody>
    </Table>
  )
}
