import { useState } from 'react'
import { z } from 'zod'
import { useForm, useWatch, type FieldErrors } from 'react-hook-form'
import { zodResolver } from '@hookform/resolvers/zod'
import { KeyRound, Loader2, Lock, Mail, UserPlus } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { apiRequest } from '@/api/client'
import { Button } from '@/components/ui/button'
import { RequestErrorToast } from '@/components/request-error-toast'
import { HumanVerification } from '@/features/auth/human-verification'
import { AuthField } from '../../auth-field'
import '../../auth.css'
import { Consent } from '../../consent'
import { OAuthButtons } from '../../oauth-buttons'
import { useAuthPolicy } from '../../use-auth-policy'
import { EmailVerification } from './email-verification'

type Registration = {
  email: string
  password: string
}

function deriveDisplayName(email: string) {
  const local = email.trim().split('@')[0]?.trim() || 'user'
  return local.slice(0, 160)
}

export function SignUpForm() {
  const { t } = useTranslation()
  const [verifying, setVerifying] = useState(
    () => window.location.hash === '#verify-email'
  )
  const policy = useAuthPolicy()
  const [invitation, setInvitation] = useState(
    () => new URLSearchParams(window.location.search).get('ref') ?? ''
  )
  const [consent, setConsent] = useState<number | null>(null)
  const schema = z.object({
    email: z.email(t('auth.email_invalid')),
    password: z
      .string()
      .min(12, t('identity.passwordLength'))
      .max(256, t('identity.passwordLength')),
  })
  const {
    register,
    control,
    handleSubmit,
    getValues,
    resetField,
    formState: { errors, isSubmitting },
  } = useForm<Registration>({
    resolver: zodResolver(schema),
    defaultValues: {
      email: '',
      password: '',
    },
  })
  const oauthEmail = useWatch({ control, name: 'email' })

  function onInvalid(fieldErrors: FieldErrors<Registration>) {
    toast.error(
      Object.values(fieldErrors)
        .map((error) => error?.message)
        .filter(Boolean)
        .join(' · '),
      { id: 'sign-up-error' }
    )
  }

  async function submit(data: Registration) {
    try {
      await apiRequest('customer', '/auth/registrations', {
        method: 'POST',
        public: true,
        body: {
          email: data.email,
          display_name: deriveDisplayName(data.email),
          password: data.password,
          invitation_code: invitation.trim() || undefined,
          ...(policy.data?.supports_consent
            ? { consent_revision: consent }
            : {}),
        },
      })
      resetField('password')
      toast.success(t('identity.requestAccepted'))
      if (policy.data?.verification_required) setVerifying(true)
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'), {
        id: 'sign-up-error',
      })
    }
  }

  if (verifying) {
    return (
      <EmailVerification
        email={getValues('email')}
        onBack={() => setVerifying(false)}
      />
    )
  }

  return (
    <form
      noValidate
      onSubmit={handleSubmit(submit, onInvalid)}
      className='auth-step grid gap-4'
    >
      {policy.isError ? (
        <RequestErrorToast
          message={policy.error.message}
          retry={() => void policy.refetch()}
        />
      ) : policy.data && !policy.data.registration_enabled ? (
        <div
          role='status'
          className='rounded-lg border border-border bg-muted/50 px-3 py-2 text-xs text-muted-foreground'
        >
          {t('identity.registrationDisabled')}
        </div>
      ) : null}

      <AuthField
        label={t('auth.email')}
        icon={Mail}
        type='email'
        placeholder={t('auth.email_placeholder')}
        autoComplete='username'
        error={errors.email?.message}
        {...register('email')}
      />
      <AuthField
        label={t('auth.password')}
        icon={Lock}
        type='password'
        placeholder={t('auth.create_password_placeholder')}
        hint={t('auth.password_min_hint')}
        autoComplete='new-password'
        error={errors.password?.message}
        {...register('password')}
      />
      <AuthField
        label={t('commerce.invitationCode')}
        optionalLabel={t('auth.optional')}
        icon={KeyRound}
        type='text'
        placeholder={t('auth.invitation_placeholder')}
        autoComplete='off'
        maxLength={32}
        value={invitation}
        onChange={(event) => setInvitation(event.target.value)}
      />
      <Consent revision={consent} onChange={setConsent} />
      <HumanVerification />
      <Button
        type='submit'
        className='h-10 w-full rounded-lg bg-blue-600 text-sm font-medium text-white shadow-xs hover:bg-blue-700 dark:bg-blue-600 dark:hover:bg-blue-500'
        disabled={
          isSubmitting ||
          (!policy.data?.registration_enabled && !invitation.trim()) ||
          Boolean(
            policy.data?.agreement?.enabled && consent !== policy.data.revision
          )
        }
      >
        {isSubmitting ? (
          <Loader2 className='size-4 animate-spin' aria-hidden='true' />
        ) : (
          <UserPlus className='size-4' aria-hidden='true' />
        )}
        {t('auth.continue')}
      </Button>
      {policy.data?.registration_enabled && (
        <OAuthButtons
          consent={consent}
          email={oauthEmail}
          displayName={oauthEmail ? deriveDisplayName(oauthEmail) : undefined}
        />
      )}
    </form>
  )
}
