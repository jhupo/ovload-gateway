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
  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (pending || !customer || !event.currentTarget.reportValidity()) return
    const sessionId = session!.id
    setPending(true)
    try {
      const { data } = await apiRequest<CustomerProfile>(
        'customer',
        '/profile',
        {
          method: 'PATCH',
          revision: customer.revision,
          body: { display_name: name.trim() },
        }
      )
      if (useIdentitySession.getState().session?.id !== sessionId) return
      useIdentitySession.getState().setProfile(data)
      setNameDraft(null)
      toast.success(t('identity.saved'))
    } catch (error) {
      if (useIdentitySession.getState().session?.id !== sessionId) return
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setPending(false)
    }
  }
  async function changePassword(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (pending) return
    const form = event.currentTarget
    const sessionId = session!.id
    if (!form.reportValidity()) return
    const values = new FormData(form)
    const password = String(values.get('new_password'))
    if (password === values.get('current_password')) {
      toast.error(t('identity.passwordUnchanged'))
      form.querySelector<HTMLInputElement>('[name=new_password]')?.focus()
      return
    }
    if (new TextEncoder().encode(password).length > 256) {
      toast.error(t('identity.passwordRule'))
      return
    }
    if (values.get('new_password') !== values.get('confirmation')) {
      setPasswordMismatch(true)
      toast.error(t('identity.passwordMismatch'), { id: `${id}-confirmation` })
      form.querySelector<HTMLInputElement>('[name=confirmation]')?.focus()
      return
    }
    setPending(true)
    try {
      await apiRequest(session!.audience, '/profile/password-change', {
        method: 'POST',
        revision: profile!.revision,
        body: {
          current_password: values.get('current_password'),
          new_password: values.get('new_password'),
        },
      })
      if (useIdentitySession.getState().session?.id !== sessionId) return
      skipBlock.current = true
      form.reset()
      setPasswordDirty(false)
      toast.success(t('identity.passwordChanged'))
      useIdentitySession.getState().clear()
    } catch (error) {
      if (useIdentitySession.getState().session?.id !== sessionId) return
      if (error instanceof ApiError && error.status === 401) {
        try {
          await apiRequest(session!.audience, '/session')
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
  return (
    <>
      {actionTarget &&
        customer &&
        createPortal(
          <>
            <Button
              type='button'
              variant='outline'
              disabled={!dirty || pending}
              onClick={() => setDiscardOpen(true)}
            >
              {t('generalSettings.reset')}
            </Button>
            <Button
              type='submit'
              form={`${id}-profile`}
              disabled={!dirty || pending}
            >
              <Save className='size-4' aria-hidden='true' />
              {t('personalProfile.save')}
            </Button>
          </>,
          actionTarget
        )}
      <div className='grid max-w-5xl items-start gap-5 @3xl/profile:grid-cols-[minmax(14rem,1fr)_minmax(0,2fr)]'>
        <ProfileSummary />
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
            <CardContent className='px-5'>
              <form
                id={`${id}-profile`}
                onSubmit={save}
                className='space-y-4'
              >
                <div className='grid gap-4 @4xl/profile:grid-cols-2'>
                  <FieldLayout id={`${id}-name`} label={t('identity.displayName')}>
                    <Input
                      id={`${id}-name`}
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
                </div>
                {!actionTarget && (
                  <div className='flex justify-end'>
                    <Button disabled={!dirty || pending}>
                      <Save className='size-4' aria-hidden='true' />
                      {t('personalProfile.save')}
                    </Button>
                  </div>
                )}
              </form>
            </CardContent>
          </Card>
        )}
        <Card
          className='min-w-0 gap-5 py-5 shadow-xs'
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
          <CardContent className='px-5'>
            <form
              onSubmit={changePassword}
              onChange={() => {
                setPasswordDirty(true)
                setPasswordMismatch(false)
              }}
              className='space-y-4'
            >
              <p className='text-sm text-muted-foreground'>{t('identity.passwordRule')}</p>
              <FieldLayout id={`${id}-current_password`} label={t('identity.currentPassword')}>
                <PasswordInput
                  id={`${id}-current_password`}
                  name='current_password'
                  required
                  minLength={1}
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
                    required
                    minLength={12}
                    maxLength={256}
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
                    required
                    minLength={12}
                    maxLength={256}
                    autoComplete='new-password'
                    disabled={pending}
                    aria-invalid={passwordMismatch || undefined}
                    aria-describedby={passwordMismatch ? `${id}-confirmation-error` : undefined}
                  />
                </FieldLayout>
              </div>
              <div className='flex justify-end pt-1'>
                <Button disabled={pending || !passwordDirty}>
                  {t('personalProfile.changePassword')}
                </Button>
              </div>
            </form>
          </CardContent>
        </Card>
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
            setNameDraft(null)
            setDiscardOpen(false)
          }
        }}
      />
    </>
  )
}
