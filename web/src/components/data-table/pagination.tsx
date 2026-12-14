import { type ReactNode } from 'react'
import {
  ChevronLeftIcon,
  ChevronRightIcon,
  DoubleArrowLeftIcon,
  DoubleArrowRightIcon,
} from '@radix-ui/react-icons'
import { type Table } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import { cn, getPageNumbers } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'

type DataTablePaginationProps<TData> = {
  table: Table<TData>
  className?: string
  actions?: ReactNode
}

export function CursorPagination<T>({
  cursors,
  nextCursor,
  onCursorsChange,
  onPageSizeChange,
  ...controls
}: {
  cursors: T[]
  nextCursor: T | null | undefined
  onCursorsChange: (cursors: T[]) => void
  pageSize: number
  onPageSizeChange: (size: number) => void
  pageSizeOptions?: number[]
  disabled?: boolean
}) {
  return (
    <DataTablePaginationControls
      {...controls}
      pageIndex={cursors.length}
      {...(nextCursor === null
        ? { pageCount: cursors.length + 1 }
        : { hasNextPage: nextCursor !== undefined })}
      onPageSizeChange={(size) => {
        onPageSizeChange(size)
        onCursorsChange([])
      }}
      onPageChange={(index) => {
        if (index < cursors.length) onCursorsChange(cursors.slice(0, index))
        if (index === cursors.length + 1 && nextCursor != null) {
          onCursorsChange([...cursors, nextCursor])
        }
      }}
    />
  )
}

export function DataTablePagination<TData>({
  table,
  className,
  actions,
}: DataTablePaginationProps<TData>) {
  return (
    <DataTablePaginationControls
      pageIndex={table.getState().pagination.pageIndex}
      pageSize={table.getState().pagination.pageSize}
      pageCount={table.getPageCount()}
      onPageChange={(page) => table.setPageIndex(page)}
      onPageSizeChange={(size) => table.setPageSize(size)}
      className={className}
      actions={actions}
    />
  )
}

export function DataTablePaginationControls({
  pageIndex,
  pageSize,
  pageCount,
  hasNextPage,
  pageSizeOptions = [10, 20, 30, 40, 50],
  onPageChange,
  onPageSizeChange,
  disabled = false,
  compact = false,
  className,
  actions,
}: {
  pageIndex: number
  pageSize: number
  pageSizeOptions?: number[]
  onPageChange: (page: number) => void
  onPageSizeChange: (size: number) => void
  disabled?: boolean
  compact?: boolean
  className?: string
  actions?: ReactNode
} & (
  | { pageCount: number; hasNextPage?: never }
  | { pageCount?: never; hasNextPage: boolean }
)) {
  const currentPage = pageIndex + 1
  const totalPages = pageCount === undefined
    ? currentPage + Number(hasNextPage)
    : Math.max(1, pageCount)
  const pageNumbers = getPageNumbers(currentPage, totalPages)
  const { t } = useTranslation()
  const pageLabel = pageCount === undefined
    ? t('data_table.current_page', { current: currentPage })
    : t('data_table.page_of', { current: currentPage, total: totalPages })
  return (
    <div className={cn('@container/pagination min-w-0 px-2', className)}>
      <div className={cn(
        'flex flex-wrap items-center justify-between gap-2',
        !compact && '@max-[46rem]/pagination:flex-col-reverse',
        actions && 'gap-3'
      )}>
        <div
          className={cn(
            'flex items-center justify-between gap-2',
            !compact && 'w-full @[46rem]/pagination:w-auto',
          )}
        >
          <div
            className={cn(
              'flex items-center justify-center text-sm font-medium text-nowrap',
              compact ? 'text-xs text-muted-foreground' : '@[46rem]/pagination:hidden'
            )}
          >
            {pageLabel}
          </div>
          <div
            className={cn(
              'flex items-center gap-2',
              !compact && '@max-[46rem]/pagination:flex-row-reverse'
            )}
          >
            <Select
              disabled={disabled}
              value={`${pageSize}`}
              onValueChange={(value) => {
                onPageSizeChange(Number(value))
              }}
            >
              <SelectTrigger
                size='sm'
                className='h-8 w-17.5'
                aria-label={t('data_table.rows_per_page')}
              >
                <SelectValue placeholder={pageSize} />
              </SelectTrigger>
              <SelectContent side='top'>
                {pageSizeOptions.map((pageSize) => (
                  <SelectItem key={pageSize} value={`${pageSize}`}>
                    {pageSize}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            {!compact && (
              <p className='hidden text-sm font-medium whitespace-nowrap @sm/pagination:block'>
                {t('data_table.rows_per_page')}
              </p>
            )}
          </div>
        </div>

        {actions && (
          <div className='flex justify-center @[46rem]/pagination:flex-1'>{actions}</div>
        )}
        <div className={cn('flex items-center', !compact && '@[46rem]/pagination:gap-4')}>
          {!compact && (
            <div className='flex items-center justify-center text-sm font-medium text-nowrap @max-[46rem]/pagination:hidden'>
              {pageLabel}
            </div>
          )}
          <div className={cn('flex items-center', compact ? 'gap-1' : 'gap-2')}>
            {!compact && (
              <Button
                type='button'
                variant='outline'
                size='icon-sm'
                className='@max-md/pagination:hidden'
                onClick={() => onPageChange(0)}
                disabled={disabled || pageIndex <= 0}
              >
                <span className='sr-only'>{t('data_table.first_page')}</span>
                <DoubleArrowLeftIcon className='h-4 w-4' />
              </Button>
            )}
            <Button
              type='button'
              variant='outline'
              size='icon-sm'
              onClick={() => onPageChange(pageIndex - 1)}
              disabled={disabled || pageIndex <= 0}
            >
              <span className='sr-only'>{t('data_table.previous_page')}</span>
              <ChevronLeftIcon className='h-4 w-4' />
            </Button>

            {/* Page number buttons */}
            {pageNumbers.map((pageNumber, index) => (
              <div
                key={`${pageNumber}-${index}`}
                className={cn('flex items-center',
                  pageNumber !== currentPage && '@max-lg/pagination:hidden'
                )}
              >
                {typeof pageNumber === 'string' ? (
                  <span className='px-1 text-sm text-muted-foreground'>...</span>
                ) : (
                  <Button
                    type='button'
                    disabled={disabled}
                    variant={currentPage === pageNumber ? 'default' : 'outline'}
                    size='sm'
                    className='min-w-8'
                    aria-current={currentPage === pageNumber ? 'page' : undefined}
                    onClick={() => onPageChange(pageNumber - 1)}
                  >
                    <span className='sr-only'>
                      {t('data_table.go_to_page', { page: pageNumber })}
                    </span>
                    {pageNumber}
                  </Button>
                )}
              </div>
            ))}

            <Button
              type='button'
              variant='outline'
              size='icon-sm'
              onClick={() => onPageChange(pageIndex + 1)}
              disabled={disabled || pageIndex >= totalPages - 1}
            >
              <span className='sr-only'>{t('data_table.next_page')}</span>
              <ChevronRightIcon className='h-4 w-4' />
            </Button>
            {!compact && (
              <Button
                type='button'
                variant='outline'
                size='icon-sm'
                className='@max-md/pagination:hidden'
                onClick={() => onPageChange(totalPages - 1)}
                disabled={disabled || pageCount === undefined || pageIndex >= totalPages - 1}
              >
                <span className='sr-only'>{t('data_table.last_page')}</span>
                <DoubleArrowRightIcon className='h-4 w-4' />
              </Button>
            )}
          </div>
        </div>
      </div>
    </div>
  )
}
