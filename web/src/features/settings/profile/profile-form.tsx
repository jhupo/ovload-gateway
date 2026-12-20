import { useContext, useId, useRef, useState, type FormEvent } from 'react'
import { useBlocker } from '@tanstack/react-router'
import { KeyRound, Save, UserRound } from 'lucide-react'
import { createPortal } from 'react-dom'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { ApiError } from '@/api/errors'
import { apiRequest } from '@/api/client'
import type { CustomerProfile } from '@/api/types'
import {
  hasIdentitySession,
  useIdentitySession,
} from '@/stores/identity-session'
import { Button } from '@/components/ui/button'
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { FieldLayout } from '@/components/field-layout'
import { PasswordInput } from '@/components/password-input'
import { RequestErrorToast } from '@/components/request-error-toast'
import { SettingsActionTargetContext } from '../action-target'
import { ProfileSummary } from './profile-summary'

export function ProfileForm() {
  const session = useIdentitySession((state) => state.session)
  const owner = session
    ? `${session.audience}:${session.tenant_id}:${session.user_id ?? session.principal_id}`
    : 'signed-out'
  return <ProfileFormContent key={owner} />
}

function ProfileFormContent() {
  const { t } = useTranslation()
  const id = useId()
  const actionTarget = useContext(SettingsActionTargetContext)
  const profile = useIdentitySession((s) => s.profile)
  const session = useIdentitySession((s) => s.session)
  const [nameDraft, setNameDraft] = useState<string | null>(null)
  const [pending, setPending] = useState(false)
  const [passwordDirty, setPasswordDirty] = useState(false)
  const [passwordMismatch, setPasswordMismatch] = useState(false)
  const [discardOpen, setDiscardOpen] = useState(false)
  const skipBlock = useRef(false)
  const formRef = useRef<HTMLFormElement>(null)
  const customer =
    session?.audience === 'customer' && profile && 'display_name' in profile
      ? profile
      : null
  const name = nameDraft ?? customer?.display_name ?? ''
  const dirty = !!customer && name !== customer.display_name
  const blocker = useBlocker({
    shouldBlockFn: () =>
      hasIdentitySession() &&
      !skipBlock.current &&
      (dirty || passwordDirty || pending),
    enableBeforeUnload: dirty || passwordDirty,
    withResolver: true,
  })
  if (!profile || !session)
    return <RequestErrorToast message={t('identity.profileUnavailable')} />
  const canSave = (dirty || passwordDirty) && !pending
  const resetDrafts = () => {
    setNameDraft(null)
    formRef.current?.reset()
    setPasswordDirty(false)
    setPasswordMismatch(false)
  }

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!canSave) return
    const form = event.currentTarget
    const displayName = name.trim()
    if (dirty && !displayName) {
      toast.error(t('identity.errors.invalid_input'))
      form.querySelector<HTMLInputElement>('[name=display_name]')?.focus()
      return
    }
    const values = new FormData(form)
    const currentPassword = String(values.get('current_password') ?? '')
    const newPassword = String(values.get('new_password') ?? '')
    if (passwordDirty) {
      if (
        !currentPassword ||
        newPassword.length < 12 ||
        new TextEncoder().encode(newPassword).length > 256
      ) {
        toast.error(t('identity.passwordRule'))
        return
      }
      if (newPassword === currentPassword) {
        toast.error(t('identity.passwordUnchanged'))
        form.querySelector<HTMLInputElement>('[name=new_password]')?.focus()
        return
      }
      if (newPassword !== values.get('confirmation')) {
        setPasswordMismatch(true)
        toast.error(t('identity.passwordMismatch'), { id: `${id}-confirmation` })
        form.querySelector<HTMLInputElement>('[name=confirmation]')?.focus()
        return
      }
    }

    const { id: sessionId, audience } = session
    let revision = profile.revision
    let changingPassword = false
    setPending(true)
    try {
      if (dirty) {
        const { data } = await apiRequest<CustomerProfile>(
          'customer',
          '/profile',
          { method: 'PATCH', revision, body: { display_name: displayName } }
        )
        if (useIdentitySession.getState().session?.id !== sessionId) return
        useIdentitySession.getState().setProfile(data)
        revision = data.revision
        setNameDraft(null)
        toast.success(t('identity.saved'))
      }
      if (!passwordDirty) return

      changingPassword = true
      await apiRequest(audience, '/profile/password-change', {
        method: 'POST',
        revision,
        body: {
          current_password: currentPassword,
          new_password: newPassword,
        },
      })
      if (useIdentitySession.getState().session?.id !== sessionId) return
      skipBlock.current = true
      resetDrafts()
      toast.success(t('identity.passwordChanged'))
      useIdentitySession.getState().clear()
    } catch (error) {
      if (useIdentitySession.getState().session?.id !== sessionId) return
      if (changingPassword && error instanceof ApiError && error.status === 401) {
        try {
          await apiRequest(audience, '/session')
        } catch (verificationError) {
          if (useIdentitySession.getState().session?.id === sessionId)
            toast.error(verificationError instanceof Error ? verificationError.message : t('auth.error'))
          return
        }
        if (useIdentitySession.getState().session?.id !== sessionId) return
        toast.error(t('identity.wrongPassword'))
        requestAnimationFrame(() => {
          if (form.isConnected) form.querySelector<HTMLInputElement>('[name=current_password]')?.select()
        })
        return
      }
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setPending(false)
    }
  }
  const saveButton = (
    <Button type='submit' form={`${id}-profile`} disabled={!canSave}>
      <Save className='size-4' aria-hidden='true' />
      {t('personalProfile.save')}
    </Button>
  )
  return (
    <>
      {actionTarget &&
        createPortal(
          <>
            <Button
              type='button'
              variant='outline'
              disabled={!canSave}
              onClick={() => setDiscardOpen(true)}
            >
              {t('generalSettings.reset')}
            </Button>
            {saveButton}
          </>,
          actionTarget
        )}
      <div className='grid max-w-5xl items-stretch gap-5 @3xl/profile:grid-cols-[minmax(14rem,1fr)_minmax(0,2fr)]'>
        <ProfileSummary />
        <form
          id={`${id}-profile`}
          ref={formRef}
          noValidate
          onSubmit={save}
          onChange={(event) => {
            if (
              event.target instanceof HTMLInputElement &&
              event.target.name === 'display_name'
            ) return
            const values = new FormData(event.currentTarget)
            setPasswordDirty(
              Boolean(
                values.get('current_password') ||
                  values.get('new_password') ||
                  values.get('confirmation')
              )
            )
            setPasswordMismatch(false)
          }}
          className='grid min-w-0'
        >
          <div className='flex min-w-0 flex-col gap-5'>
            {customer && (
              <Card className='min-w-0 gap-5 py-5 shadow-xs'>
                <CardHeader className='border-b px-5 pb-4'>
                  <CardTitle className='flex items-center gap-2 text-base font-semibold'>
                    <UserRound
                      className='size-4 text-muted-foreground'
                      aria-hidden='true'
                    />
                    <span>{t('personalProfile.title')}</span>
                  </CardTitle>
                </CardHeader>
                <CardContent className='grid gap-4 px-5 @4xl/profile:grid-cols-2'>
                  <FieldLayout id={`${id}-name`} label={t('identity.displayName')}>
                    <Input
                      id={`${id}-name`}
                      name='display_name'
                      value={name}
                      required
                      maxLength={160}
                      autoComplete='nickname'
                      onChange={(e) => setNameDraft(e.target.value)}
                      disabled={pending}
                    />
                  </FieldLayout>
                  <FieldLayout id={`${id}-email`} label={t('identity.email')}>
                    <Input
                      id={`${id}-email`}
                      value={customer.email}
                      readOnly
                      className='text-muted-foreground'
                    />
                  </FieldLayout>
                </CardContent>
              </Card>
            )}
            <Card
              className='min-w-0 flex-1 gap-5 py-5 shadow-xs'
              aria-labelledby={`${id}-password-title`}
            >
              <CardHeader className='border-b px-5 pb-4'>
                <CardTitle
                  id={`${id}-password-title`}
                  className='flex items-center gap-2 text-base font-semibold'
                >
                  <KeyRound
                    className='size-4 text-muted-foreground'
                    aria-hidden='true'
                  />
                  <span>{t('personalProfile.changePassword')}</span>
                </CardTitle>
              </CardHeader>
              <CardContent className='space-y-4 px-5'>
                <FieldLayout id={`${id}-current_password`} label={t('identity.currentPassword')}>
                  <PasswordInput
                    id={`${id}-current_password`}
                    name='current_password'
                    maxLength={256}
                    autoComplete='current-password'
                    disabled={pending}
                  />
                </FieldLayout>
                <div className='grid gap-4 @4xl/profile:grid-cols-2'>
                  <FieldLayout id={`${id}-new_password`} label={t('identity.newPassword')}>
                    <PasswordInput
                      id={`${id}-new_password`}
                      name='new_password'
                      autoComplete='new-password'
                      disabled={pending}
                    />
                  </FieldLayout>
                  <FieldLayout
                    id={`${id}-confirmation`}
                    label={t('identity.confirmPassword')}
                    error={passwordMismatch ? t('identity.passwordMismatch') : undefined}
                  >
                    <PasswordInput
                      id={`${id}-confirmation`}
                      name='confirmation'
                      autoComplete='new-password'
                      disabled={pending}
                      aria-invalid={passwordMismatch || undefined}
                      aria-describedby={passwordMismatch ? `${id}-confirmation-error` : undefined}
                    />
                  </FieldLayout>
                </div>
              </CardContent>
            </Card>
            {!actionTarget && <div className='flex justify-end'>{saveButton}</div>}
          </div>
        </form>
      </div>
      <ConfirmDialog
        open={discardOpen || blocker.status === 'blocked'}
        onOpenChange={(open) => {
          if (!open) {
            setDiscardOpen(false)
            blocker.reset?.()
          }
        }}
        title={t('generalSettings.discard')}
        desc={<span className='sr-only'>{t('generalSettings.discard')}</span>}
        confirmText={t('generalSettings.discardAction')}
        handleConfirm={() => {
          if (blocker.status === 'blocked') blocker.proceed()
          else {
            resetDrafts()
            setDiscardOpen(false)
          }
        }}
      />
    </>
  )
}
