import { type ReactNode } from 'react'
import { Cross2Icon } from '@radix-ui/react-icons'
import { type Table } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { DataTableFacetedFilter } from './faceted-filter'
import { DataTableToolbarLayout } from './toolbar-layout'
import { DataTableViewOptions } from './view-options'

type DataTableToolbarProps<TData> = {
  table: Table<TData>
  searchPlaceholder?: string | false
  searchKey?: string
  leading?: ReactNode
  filterActions?: ReactNode
  actions?: ReactNode
  onResetFilters?: () => void
  filters?: {
    columnId: string
    title: string
    disabled?: boolean
    selectionMode?: 'single' | 'multiple'
    options: {
      label: string
      value: string
      icon?: React.ComponentType<{ className?: string }>
    }[]
  }[]
}

export function DataTableToolbar<TData>({
  table,
  searchPlaceholder,
  searchKey,
  leading,
  filterActions,
  actions,
  onResetFilters,
  filters = [],
}: DataTableToolbarProps<TData>) {
  const isFiltered =
    table.getState().columnFilters.length > 0 || table.getState().globalFilter
  const { t } = useTranslation()

  const placeholder = searchPlaceholder || t('data_table.filter')

  return (
    <DataTableToolbarLayout
      actions={
        <>
          {actions}
          <DataTableViewOptions table={table} />
        </>
      }
    >
      {leading}
      {searchPlaceholder === false ? null : searchKey ? (
        <Input
          aria-label={placeholder}
          placeholder={placeholder}
          value={(table.getColumn(searchKey)?.getFilterValue() as string) ?? ''}
          onChange={(event) =>
            table.getColumn(searchKey)?.setFilterValue(event.target.value)
          }
          className='h-8 w-full sm:w-56'
        />
      ) : (
        <Input
          aria-label={placeholder}
          placeholder={placeholder}
          value={table.getState().globalFilter ?? ''}
          onChange={(event) => table.setGlobalFilter(event.target.value)}
          className='h-8 w-full sm:w-56'
        />
      )}
      {filters.map((filter) => {
        const column = table.getColumn(filter.columnId)
        if (!column) return null
        return (
          <fieldset
            key={filter.columnId}
            disabled={filter.disabled}
            className='contents'
          >
            <DataTableFacetedFilter
              column={column}
              title={filter.title}
              options={filter.options}
              selectionMode={filter.selectionMode}
            />
          </fieldset>
        )
      })}
      {filterActions}
      {isFiltered && (
        <Button
          type='button'
          variant='ghost'
          onClick={onResetFilters ?? (() => {
            table.resetColumnFilters()
            table.setGlobalFilter('')
          })}
          size='sm'
          className='px-2 lg:px-3'
        >
          {t('data_table.reset')}
          <Cross2Icon className='ms-2 h-4 w-4' />
        </Button>
      )}
    </DataTableToolbarLayout>
  )
}
