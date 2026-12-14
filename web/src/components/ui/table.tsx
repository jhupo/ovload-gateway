import * as React from 'react'
import { cn } from '@/lib/utils'

function Table({
  className,
  containerClassName,
  ...props
}: React.ComponentProps<'table'> & { containerClassName?: string }) {
  return (
    <div
      data-slot='table-container'
      className={cn(
        'relative min-w-0 w-full overscroll-contain overflow-x-auto [scrollbar-gutter:stable]',
        containerClassName
      )}
    >
      <table
        data-slot='table'
        className={cn('w-full caption-bottom text-sm', className)}
        {...props}
      />
    </div>
  )
}

function TableHeader({ className, ...props }: React.ComponentProps<'thead'>) {
  return (
    <thead
      data-slot='table-header'
      className={cn('[&_tr]:border-b [&_tr]:hover:bg-transparent', className)}
      {...props}
    />
  )
}

function TableBody({ className, ...props }: React.ComponentProps<'tbody'>) {
  return (
    <tbody
      data-slot='table-body'
      className={cn('[&_tr:last-child]:border-0', className)}
      {...props}
    />
  )
}

function TableRow({ className, ...props }: React.ComponentProps<'tr'>) {
  return (
    <tr
      data-slot='table-row'
      className={cn(
        'group/row border-b transition-colors duration-150 hover:bg-muted/50 has-[>td[colspan]]:hover:bg-transparent data-[state=selected]:bg-primary/[0.04]',
        className
      )}
      {...props}
    />
  )
}

function TableHead({
  className,
  rowActions,
  ...props
}: React.ComponentProps<'th'> & { rowActions?: boolean }) {
  return (
    <th
      data-slot='table-head'
      className={cn(
        'h-10 px-2 text-start align-middle font-medium whitespace-nowrap text-foreground *:[[role=checkbox]]:translate-y-0.5',
        className,
        rowActions && 'px-2 text-end'
      )}
      {...props}
    />
  )
}

function TableCell({
  className,
  rowActions,
  ...props
}: React.ComponentProps<'td'> & { rowActions?: boolean }) {
  return (
    <td
      data-slot='table-cell'
      className={cn(
        'p-2 text-left align-middle whitespace-nowrap *:[[role=checkbox]]:translate-y-0.5',
        className,
        rowActions && 'px-2 text-end whitespace-nowrap md:[&_[data-slot=button][data-size^=icon]]:size-8'
      )}
      {...props}
    />
  )
}

export {
  Table,
  TableHeader,
  TableBody,
  TableHead,
  TableRow,
  TableCell,
}
