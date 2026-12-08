import { Fragment } from 'react'
import { Link } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { Checkbox } from '@/components/ui/checkbox'
import { RequestErrorToast } from '@/components/request-error-toast'
import { useAuthPolicy } from './use-auth-policy'

export function Consent({
  revision,
  onChange,
  enabled = true,
}: {
  revision: number | null
  onChange: (value: number | null) => void
  enabled?: boolean
}) {
  const { t, i18n } = useTranslation()
  const policy = useAuthPolicy()
  const agreement = policy.data?.agreement

  if (!enabled) return null
  if (policy.isError) {
    return (
      <RequestErrorToast
        message={policy.error.message}
        retry={() => void policy.refetch()}
      />
    )
  }
  if (!policy.data || !agreement?.enabled) return null

  const documents = agreement.documents
  const separator = i18n.language.toLowerCase().startsWith('zh') ? '、' : ', '

  return (
    <label className='flex cursor-pointer items-start gap-2.5 text-xs leading-5 text-muted-foreground select-none'>
      <Checkbox
        className='mt-0.5 border-input data-[state=checked]:border-blue-600 data-[state=checked]:bg-blue-600 data-[state=checked]:text-white'
        checked={revision === policy.data.revision}
        onCheckedChange={(checked) =>
          onChange(checked === true ? policy.data.revision : null)
        }
      />
      <span>
        {documents.length > 0 ? (
          <>
            {t('authConsent.agree_prefix')}
            {documents.map((doc, index) => (
              <Fragment key={doc.id}>
                {index > 0 && separator}
                <Link
                  to='/legal/$slug'
                  params={{ slug: doc.slug }}
                  target='_blank'
                  rel='noopener noreferrer'
                  onClick={(event) => event.stopPropagation()}
                  className='font-medium text-blue-600 underline-offset-4 hover:underline dark:text-blue-400'
                >
                  {doc.title}
                </Link>
              </Fragment>
            ))}
          </>
        ) : (
          t('authConsent.accept')
        )}
      </span>
    </label>
  )
}
