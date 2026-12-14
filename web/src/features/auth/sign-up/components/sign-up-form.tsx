import { RequestErrorToast } from '@/components/request-error-toast'
import { useState } from 'react'
import { z } from 'zod'
import { useForm, useWatch } from 'react-hook-form'
import { zodResolver } from '@hookform/resolvers/zod'
import { KeyRound, Loader2, Lock, Mail, UserPlus } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { apiRequest } from '@/api/client'
import { Button } from '@/components/ui/button'
import { HumanVerification } from '@/features/auth/human-verification'
import { emailAddress, newPassword } from '../../auth-validation'
import { AuthField } from '../../auth-field'
import { AuthPolicyNotice } from '../../auth-policy-notice'
import '../../auth.css'
import { Consent } from '../../consent'
import { OAuthButtons } from '../../oauth-buttons'
import { isAgreementChanged, useAuthConsent, useAuthPolicy } from '../../use-auth-policy'

const schema = z.object({ email: emailAddress, password: newPassword })

function deriveDisplayName(email: string) {
  const local = email.trim().split('@')[0]?.trim() || 'user'
  return local.slice(0, 160)
}

export function SignUpForm({
  agreementChanged,
  email,
  invitation,
  onInvitationChange,
  onRegistered,
}: {
  agreementChanged: boolean
  email: string
  invitation: string
  onInvitationChange: (value: string) => void
  onRegistered: (address: string, needsVerification: boolean) => Promise<void>
}) {
  const { t } = useTranslation()
  const policy = useAuthPolicy()
  const inviteOnly = policy.data?.registration_enabled === false
  const consentState = useAuthConsent(policy)
  const { consent, setAccepted } = consentState
  const [reviewAgreement, setReviewAgreement] = useState(agreementChanged)
  const [submitError, setSubmitError] = useState<string>()
  const blocked = consentState.blocked || consentState.publicationPending ||
    (!policy.data?.registration_enabled && !invitation.trim())

  function refreshAgreement() {
    setAccepted(false)
    setReviewAgreement(true)
    void policy.refetch()
  }
  const {
    register,
    control,
    handleSubmit,
    resetField,
    formState: { errors, isSubmitting, submitCount },
  } = useForm({
    resolver: zodResolver(schema),
    defaultValues: {
      email,
      password: '',
    },
  })
  const oauthEmail = useWatch({ control, name: 'email' })

  async function submit(data: z.infer<typeof schema>) {
    if (blocked) return
    setSubmitError(undefined)
    try {
      await apiRequest('customer', '/auth/registrations', {
        method: 'POST',
        public: true,
        body: {
          email: data.email,
          display_name: deriveDisplayName(data.email),
          password: data.password,
          invitation_code: invitation.trim() || undefined,
          consent,
        },
      })
      resetField('password')
      toast.success(t('identity.requestAccepted'))
      await onRegistered(data.email, policy.data?.verification_required === true)
    } catch (error) {
      if (isAgreementChanged(error)) {
        refreshAgreement()
        return
      }
      setSubmitError(error instanceof Error ? error.message : t('auth.error'))
    }
  }

  const validation = errors.email?.message ?? errors.password?.message
  return (
    <form
      noValidate
      onSubmit={(event) => {
        event.preventDefault()
        if (blocked || isSubmitting) return
        void handleSubmit(submit)(event)
      }}
      className='auth-step grid gap-3 sm:gap-4'
    >
      {inviteOnly ? (
        <div
          role='status'
          className='rounded-lg border border-border bg-muted/50 px-3 py-2 text-xs text-muted-foreground'
        >
          {t('auth.invite_only')}
        </div>
      ) : null}

      <AuthField
        label={t('auth.email')}
        icon={Mail}
        type='email'
        placeholder={t('auth.email_placeholder')}
        autoComplete='username'
        error={errors.email?.message && t(errors.email.message)}
        {...register('email')}
      />
      <AuthField
        label={t('auth.password')}
        icon={Lock}
        type='password'
        hint={t('auth.password_min_hint')}
        autoComplete='new-password'
        error={errors.password?.message && t(errors.password.message)}
        {...register('password')}
      />
      <AuthField
        label={inviteOnly ? t('auth.invitation_required') : t('auth.invitation_code')}
        icon={KeyRound}
        type='text'
        placeholder={t('auth.invitation_placeholder')}
        autoComplete='off'
        maxLength={32}
        value={invitation}
        onChange={(event) => onInvitationChange(event.target.value)}
      />
      <AuthPolicyNotice policy={policy} purpose='sign-up' />
      <RequestErrorToast
        message={validation ? t(validation) : submitError}
        attempt={submitCount}
      />
      {reviewAgreement && !consent && <RequestErrorToast message={t('auth.agreement_changed')} />}
      <Consent state={consentState} from='sign-up' />
      <HumanVerification />
      <Button
        type='submit'
        className='h-11 w-full'
        disabled={isSubmitting || blocked}
      >
        {isSubmitting ? (
          <Loader2 className='size-4 animate-spin' aria-hidden='true' />
        ) : (
          <UserPlus className='size-4' aria-hidden='true' />
        )}
        {t('auth.continue')}
      </Button>
      {!consentState.publicationPending && (policy.data?.registration_enabled || invitation.trim()) && (
        <OAuthButtons
          consent={consent}
          policy={policy.data}
          blocked={blocked || isSubmitting}
          onConflict={refreshAgreement}
          email={oauthEmail}
          displayName={oauthEmail ? deriveDisplayName(oauthEmail) : undefined}
          invitation={invitation.trim() || undefined}
        />
      )}
    </form>
  )
}
