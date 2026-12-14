import { useBlocker } from '@tanstack/react-router'
import { ConfirmDialog } from '@/components/confirm-dialog'

export function SettingsDiscardDialog({
  dirty,
  resetOpen,
  onResetOpenChange,
  onDiscard,
  title,
  cancelText,
  confirmText,
}: {
  dirty: boolean
  resetOpen: boolean
  onResetOpenChange: (open: boolean) => void
  onDiscard: () => void
  title: string
  cancelText: string
  confirmText: string
}) {
  const blocker = useBlocker({
    shouldBlockFn: () => dirty,
    enableBeforeUnload: dirty,
    withResolver: true,
  })
  return (
    <ConfirmDialog
      open={resetOpen || blocker.status === 'blocked'}
      onOpenChange={(open) => {
        if (!open) {
          onResetOpenChange(false)
          blocker.reset?.()
        }
      }}
      title={title}
      desc={<span className='sr-only'>{title}</span>}
      cancelBtnText={cancelText}
      confirmText={confirmText}
      handleConfirm={() => {
        if (blocker.status === 'blocked') {
          blocker.proceed()
        } else {
          onDiscard()
          onResetOpenChange(false)
        }
      }}
    />
  )
}
