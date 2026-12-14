import { useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'

export type ErrorToastOptions = {
  retry?: () => unknown
  retryLabel?: string
  busy?: boolean
  attempt?: number
  persistent?: boolean
  warning?: boolean
}

export function useErrorToast(
  message: string | null | undefined,
  id: string,
  { retry, retryLabel, busy, attempt, persistent, warning }: ErrorToastOptions = {}
) {
  const { t } = useTranslation()
  const action = useRef(retry)
  const published = useRef<string | null>(null)
  useEffect(() => {
    action.current = retry
  }, [retry])
  const text = message && /failed to fetch|fetch failed|networkerror|network request failed|load failed/i.test(message)
    ? t('identity.errors.unavailable')
    : message
  const label = retry ? retryLabel ?? t('identity.retry') : undefined
  const actionLabel = busy && label ? t('common.loading') : label
  useEffect(() => {
    if (!text) return
    // Publish after Sonner has processed dismissals from the previous render.
    const frame = requestAnimationFrame(() => {
      published.current = id
      const notify = warning ? toast.warning : toast.error
      notify(text, {
        id,
        duration: label || persistent ? Infinity : undefined,
        dismissible: !label && !persistent,
        action: actionLabel ? {
          label: actionLabel,
          onClick: (event) => {
            // Keep the action available if the next request fails identically.
            event.preventDefault()
            if (!busy) void action.current?.()
          },
        } : undefined,
      })
    })
    return () => cancelAnimationFrame(frame)
  }, [id, text, label, actionLabel, busy, attempt, persistent, warning])
  const active = Boolean(text)
  useEffect(() => {
    if (!active) return
    return () => {
      // A cancelled first render never published a toast. Dismissing it would remove the next mount's retry action.
      if (published.current !== id) return
      published.current = null
      toast.dismiss(id)
    }
  }, [id, active])
}
