import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'

export function TableViewport({
  className,
  children,
  ...props
}: ComponentProps<'div'>) {
  return (
    <div
      {...props}
      className={cn(
        'min-h-0 min-w-0 flex-1 overflow-auto overscroll-contain rounded-md border bg-card [&_[data-slot=table-container]]:overflow-visible',
        className
      )}
    >
      {children}
    </div>
  )
}
