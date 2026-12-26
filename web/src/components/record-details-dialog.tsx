import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'

export function RecordDetailsDialog({
  open,
  title,
  description,
  closeLabel,
  onClose,
  restoreFocus,
  wide = false,
  actions,
  children,
}: {
  open: boolean
  title: string
  description: string
  closeLabel: string
  onClose: () => void
  restoreFocus: () => void
  wide?: boolean
  actions?: ReactNode
  children: ReactNode
}) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent
        className={cn(
          'flex max-h-[calc(100dvh-2rem)] flex-col gap-0 overflow-hidden p-0',
          wide ? 'sm:max-w-2xl' : 'sm:max-w-md'
        )}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          restoreFocus()
        }}
      >
        <DialogHeader className='border-b px-5 py-4 text-start'>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription className='sr-only'>{description}</DialogDescription>
        </DialogHeader>
        <div className='min-h-0 space-y-5 overflow-y-auto overscroll-contain p-5'>
          {children}
        </div>
        <DialogFooter className='border-t px-5 pt-4 pb-[max(1rem,env(safe-area-inset-bottom))]'>
          {actions}
          <Button variant='outline' onClick={onClose}>{closeLabel}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
