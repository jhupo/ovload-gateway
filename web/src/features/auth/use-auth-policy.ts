import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { authSettingsApi, type ConsentSubmission } from '@/api/auth-settings'
import { ApiError } from '@/api/errors'
import type { LegalLocale } from '@/api/legal'

export function useAuthPolicy() {
  return useQuery({
    queryKey: ['registration-policy'],
    queryFn: ({ signal }) => authSettingsApi.publicLoad(signal),
    staleTime: 60_000,
    retry: false,
  })
}

export function useAuthConsent(policy: ReturnType<typeof useAuthPolicy>) {
  const { i18n } = useTranslation()
  const locale: LegalLocale = i18n.language.toLowerCase().startsWith('zh') ? 'zh' : 'en'
  const requirement = policy.data?.consent
  const setId = requirement?.kind === 'required' ? requirement.set_id : undefined
  const scope = setId && `${setId}:${locale}`
  const [previousScope, setPreviousScope] = useState(scope)
  const [accepted, setAccepted] = useState(false)
  if (previousScope !== scope) {
    setPreviousScope(scope)
    setAccepted(false)
  }
  const consent: ConsentSubmission | undefined =
    accepted && previousScope === scope && setId ? { set_id: setId, locale } : undefined
  const blocked =
    !policy.data ||
    policy.isError ||
    (requirement?.kind === 'required' && !consent)
  return {
    locale,
    requirement,
    consent,
    blocked,
    setAccepted,
    publicationPending: requirement?.kind === 'pending_publication',
  }
}

export function isAgreementChanged(error: unknown) {
  return error instanceof ApiError && error.code === 'identity.agreement_changed'
}
