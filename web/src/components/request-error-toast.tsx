import { useId } from 'react'
import { useErrorToast, type ErrorToastOptions } from '@/hooks/use-error-toast'

export function RequestErrorToast({
  message,
  ...options
}: ErrorToastOptions & { message?: string | null }) {
  const id = useId()
  useErrorToast(message, id, options)
  return null
}
