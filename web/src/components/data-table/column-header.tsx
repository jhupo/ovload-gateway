import { useLayoutEffect, useRef } from 'react'
import {
  ArrowDownIcon,
  ArrowUpIcon,
  CaretSortIcon,
  EyeNoneIcon,
} from '@radix-ui/react-icons'
import { type Column } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'

type DataTableColumnHeaderProps<TData, TValue> =
  React.HTMLAttributes<HTMLDivElement> & {
    column: Column<TData, TValue>
    title: string
  }

export function DataTableColumnHeader<TData, TValue>({
  column,
  title,
  className,
}: DataTableColumnHeaderProps<TData, TValue>) {
  const { t } = useTranslation()
  const containerRef = useRef<HTMLDivElement>(null)
  const canSort = column.getCanSort()
  const sorted = column.getIsSorted()
  const ariaSort = canSort
    ? sorted === 'asc'
      ? 'ascending'
      : sorted === 'desc'
        ? 'descending'
        : 'none'
    : null

  useLayoutEffect(() => {
    const th = containerRef.current?.closest('th')
    if (!th) return
    if (ariaSort) {
      th.setAttribute('aria-sort', ariaSort)
    } else {
      th.removeAttribute('aria-sort')
    }
  }, [ariaSort])

  if (!canSort) {
    return (
      <div ref={containerRef} className={cn(className)}>
        {title}
      </div>
    )
  }

  return (
    <div
      ref={containerRef}
      className={cn('flex items-center space-x-2', className)}
    >
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            variant='ghost'
            size='sm'
            className='h-8 px-0 has-[>svg]:px-0 data-[state=open]:bg-accent'
          >
            <span>{title}</span>
            {sorted === 'desc' ? (
              <>
                <span className='sr-only'>, {t('data_table.desc')}</span>
                <ArrowDownIcon aria-hidden='true' className='ms-2 h-4 w-4' />
              </>
            ) : sorted === 'asc' ? (
              <>
                <span className='sr-only'>, {t('data_table.asc')}</span>
                <ArrowUpIcon aria-hidden='true' className='ms-2 h-4 w-4' />
              </>
            ) : (
              <CaretSortIcon aria-hidden='true' className='ms-2 h-4 w-4' />
            )}
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align='start'>
          <DropdownMenuItem onClick={() => column.toggleSorting(false)}>
            <ArrowUpIcon className='size-3.5 text-muted-foreground/70' />
            {t('data_table.asc')}
          </DropdownMenuItem>
          <DropdownMenuItem onClick={() => column.toggleSorting(true)}>
            <ArrowDownIcon className='size-3.5 text-muted-foreground/70' />
            {t('data_table.desc')}
          </DropdownMenuItem>
          {column.getCanHide() && (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuItem onClick={() => column.toggleVisibility(false)}>
                <EyeNoneIcon className='size-3.5 text-muted-foreground/70' />
                {t('data_table.hide')}
              </DropdownMenuItem>
            </>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}
