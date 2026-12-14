import { type ReactNode } from 'react'
import { Info } from 'lucide-react'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover'

export function MetricDetail({
  title,
  label = title,
  caption,
  className,
  children,
}: {
  title: string
  label?: string
  caption?: string
  className?: string
  children: ReactNode
}) {
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button
          type='button'
          variant='ghost'
          size='icon-sm'
          aria-label={label}
          className={cn(
            'touch-manipulation text-muted-foreground hover:text-foreground',
            caption
              ? 'h-11 w-full min-w-11 justify-between gap-0.5 px-0 text-xs font-normal'
              : 'relative size-7 max-lg:before:absolute max-lg:before:-inset-2'
          )}
        >
          {caption}
          <Info aria-hidden='true' className='size-3.5' />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        aria-label={label}
        align='end'
        collisionPadding={12}
        className={cn(
          'max-h-(--radix-popover-content-available-height) w-72 max-w-[calc(100vw-2rem)] space-y-2.5 overflow-y-auto overscroll-contain p-3.5 text-xs shadow-lg',
          className
        )}
      >
        <p className='text-sm font-semibold'>{title}</p>
        {children}
      </PopoverContent>
    </Popover>
  )
}

export function MetricDetailRow({
  label,
  value,
  className,
}: {
  label: string
  value: string
  className?: string
}) {
  return (
    <div className='flex items-baseline justify-between gap-3'>
      <dt>{label}</dt>
      <dd
        className={cn(
          'min-w-0 text-end font-mono font-medium wrap-anywhere text-foreground',
          className
        )}
      >
        {value}
      </dd>
    </div>
  )
}
