import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

export function MobileSettingsActions({
  children,
  className,
}: {
  children: ReactNode
  className?: string
}) {
  return (
    <div
      data-slot='mobile-action-bar'
      className={cn(
        'fixed inset-x-0 bottom-0 z-40 flex flex-wrap gap-2 border-t border-border/80 bg-background/95 px-4 pt-3 pb-[calc(0.75rem+env(safe-area-inset-bottom,0px))] backdrop-blur-xl supports-[backdrop-filter]:bg-background/80 md:hidden [&>button]:flex-1',
        className
      )}
    >
      {children}
    </div>
  )
}
