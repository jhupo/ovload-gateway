import { useBlocker } from '@tanstack/react-router'
import { ConfirmDialog } from '@/components/confirm-dialog'

export function SettingsDiscardDialog({
  dirty,
  title,
  cancelText,
  confirmText,
}: {
  dirty: boolean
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
      open={blocker.status === 'blocked'}
      onOpenChange={(open) => {
        if (!open) blocker.reset?.()
      }}
      title={title}
      desc={<span className='sr-only'>{title}</span>}
      cancelBtnText={cancelText}
      confirmText={confirmText}
      handleConfirm={() => blocker.proceed?.()}
    />
  )
}
