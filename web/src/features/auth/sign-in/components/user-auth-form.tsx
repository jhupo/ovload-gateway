import { RequestErrorToast } from '@/components/request-error-toast'
import { useState } from 'react'
import { zodResolver } from '@hookform/resolvers/zod'
import { z } from 'zod'
import { useForm } from 'react-hook-form'
import { useQueryClient } from '@tanstack/react-query'
import { Link, useRouter } from '@tanstack/react-router'
import { Loader2, Lock, LogIn, UserRound } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { apiRequest } from '@/api/client'
import { ApiError } from '@/api/errors'
import type { IdentitySession } from '@/api/types'
import { useIdentitySession } from '@/stores/identity-session'
import { managementHomePath } from '@/lib/route-authority'
import { returnLocation } from '@/lib/sign-in-session'
import { Button } from '@/components/ui/button'
import { HumanVerification } from '@/features/auth/human-verification'
import { AuthField } from '../../auth-field'
import { AuthPolicyNotice } from '../../auth-policy-notice'
import '../../auth.css'
import { Consent } from '../../consent'
import { OAuthButtons } from '../../oauth-buttons'
import { isAgreementChanged, useAuthConsent, useAuthPolicy } from '../../use-auth-policy'

const schema = z.object({
  login: z.string().trim().min(1, 'auth.login_required'),
  password: z.string().min(1, 'validation.password_required').max(256, 'validation.password_too_long'),
})

export function UserAuthForm({
  returnTo,
  agreementChanged = false,
}: {
  returnTo?: string
  agreementChanged?: boolean
}) {
  const { t } = useTranslation()
  const router = useRouter()
  const queryClient = useQueryClient()
  const policy = useAuthPolicy()
  const consentState = useAuthConsent(policy)
  const [submitError, setSubmitError] = useState<string>()
  const [reviewAgreement, setReviewAgreement] = useState(agreementChanged)
  const { blocked, consent, setAccepted } = consentState

  async function refreshAgreement() {
    setAccepted(false)
    setReviewAgreement(true)
    await policy.refetch()
  }
  const {
    register,
    handleSubmit,
    formState: { errors, isSubmitting, submitCount },
  } = useForm({
    resolver: zodResolver(schema),
    defaultValues: { login: '', password: '' },
  })

  async function onSubmit({ login, password }: z.infer<typeof schema>) {
    setSubmitError(undefined)
    const owner = useIdentitySession.getState().session?.id
    let authenticated = false
    try {
      const session = await useIdentitySession.getState().initialize(async () => {
        const { data: session } = await apiRequest<IdentitySession>(
          'customer',
          '/auth/sessions',
          {
            method: 'POST',
            public: true,
            body: { login, password, consent },
          }
        )
        authenticated = true
        return session
      }, () => queryClient.clear())
      const destination = returnLocation(returnTo, session.audience)
      if (destination) {
        await router.navigate({ href: destination, replace: true })
        return
      }
      await router.navigate({
        to: session.audience === 'customer' ? '/user/dashboard' : managementHomePath(),
        replace: true,
      })
    } catch (error) {
      if (
        useIdentitySession.getState().session?.id !== owner ||
        (error instanceof ApiError && error.code === 'identity.session_changed')
      ) return
      if (!authenticated && isAgreementChanged(error)) {
        await refreshAgreement()
        return
      }
      const message =
        !authenticated &&
        error instanceof ApiError &&
        error.status === 401 &&
        error.code === 'identity.unauthorized'
          ? t('auth.invalid_credentials')
          : authenticated
            ? t('auth.session_init_failed')
            : error instanceof Error
              ? error.message
              : t('auth.error')
      setSubmitError(message)
    }
  }
  const validation = errors.login?.message ?? errors.password?.message
  return (
    <form
      noValidate
      onSubmit={(event) => {
        event.preventDefault()
        if (blocked || isSubmitting) return
        void handleSubmit(onSubmit)(event)
      }}
      className='auth-step grid gap-3 sm:gap-4'
    >
      <AuthField
        label={t('auth.login')}
        icon={UserRound}
        type='text'
        autoCapitalize='none'
        spellCheck={false}
        autoComplete='username'
        error={errors.login?.message && t(errors.login.message)}
        {...register('login')}
      />
      <AuthField
        label={t('auth.password')}
        labelAction={
          <Link
            to='/forgot-password'
            className='inline-flex items-center text-xs font-medium text-primary underline-offset-4 hover:underline max-sm:-mt-2.5 max-sm:-mb-1.5 max-sm:min-h-11'
          >
            {t('auth.forgot_password_link')}
          </Link>
        }
        icon={Lock}
        type='password'
        autoComplete='current-password'
        error={errors.password?.message && t(errors.password.message)}
        {...register('password')}
      />
      <HumanVerification />
      <AuthPolicyNotice policy={policy} />
      <RequestErrorToast
        message={validation ? t(validation) : submitError}
        attempt={submitCount}
      />
      {reviewAgreement && !consent && <RequestErrorToast message={t('auth.agreement_changed')} />}
      <Consent state={consentState} from='sign-in' />
      <Button
        type='submit'
        className='h-11 w-full'
        disabled={isSubmitting || blocked}
      >
        {isSubmitting ? (
          <Loader2 className='size-4 animate-spin' aria-hidden='true' />
        ) : (
          <LogIn className='size-4' aria-hidden='true' />
        )}
        {t('auth.sign_in_btn')}
      </Button>
      {!consentState.publicationPending && <OAuthButtons
        consent={consent}
        policy={policy.data}
        blocked={blocked || isSubmitting}
        returnTo={returnLocation(returnTo, 'customer')}
        onConflict={() => void refreshAgreement()}
      />}
    </form>
  )
}
