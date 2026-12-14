import { ApiError } from '@/api/errors'
import i18n from '@/i18n'
import { toast } from 'sonner'

export function handleServerError(error: unknown) {
  if (import.meta.env.DEV) {
    // eslint-disable-next-line no-console
    console.log(error)
  }

  let errMsg = i18n.t('errors.something_went_wrong')

  if (
    error &&
    typeof error === 'object' &&
    'status' in error &&
    Number(error.status) === 204
  ) {
    errMsg = i18n.t('errors.no_content')
  }

  if (error instanceof ApiError) {
    if (error.status === 304) errMsg = i18n.t('errors.content_not_modified')
    else if (error.message) errMsg = error.message
  }

  toast.error(errMsg)
}
