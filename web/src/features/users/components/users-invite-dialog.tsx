import { useState, type FormEvent } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { CheckCircle2, Copy, Loader2, Send } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { customersApi, type CustomerInviteResult } from '@/api/customers'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Textarea } from '@/components/ui/textarea'

export function UsersInviteDialog({
  onClose,
  restoreFocus,
}: {
  onClose: () => void
  restoreFocus: () => void
}) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const [email, setEmail] = useState('')
  const [displayName, setDisplayName] = useState('')
  const [notes, setNotes] = useState('')
  const [submitting, setSubmitting] = useState(false)
  const [result, setResult] = useState<CustomerInviteResult | null>(null)
  const dirty = !result && (email !== '' || displayName !== '' || notes !== '')

  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text)
      toast.success(t('usage.copied'))
    } catch {
      toast.error(t('usage.copyFailed'))
    }
  }

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const trimmedEmail = email.trim()
    if (!trimmedEmail || submitting) return
    setSubmitting(true)
    try {
      const { data } = await customersApi.invite({
        email: trimmedEmail,
        display_name: displayName.trim() || undefined,
        role: 'user',
        notes: notes.trim(),
      })
      setResult(data)
      void queryClient.invalidateQueries({ queryKey: ['customers'] })
      void queryClient.invalidateQueries({ queryKey: ['settings-customer-options'] })
      toast.success(
        data.email_sent
          ? t('users.inviteSent')
          : t('users.inviteCreatedOffline')
      )
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setSubmitting(false)
    }
  }

  const signInUrl = result
    ? `${window.location.origin}${result.sign_in_path}`
    : ''

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !submitting) onClose()
      }}
    >
      <DialogContent
        showCloseButton={false}
        className='max-h-[calc(100dvh-2rem)] overflow-y-auto overscroll-contain sm:max-w-md'
        onEscapeKeyDown={(event) => {
          if (dirty || submitting) event.preventDefault()
        }}
        onInteractOutside={(event) => {
          if (dirty || submitting) event.preventDefault()
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          restoreFocus()
        }}
      >
        <DialogHeader className='text-start'>
          <DialogTitle className='flex items-center gap-2'>
            {result ? (
              <>
                <CheckCircle2 className='size-4 text-emerald-500' />
                {t('users.inviteCreated')}
              </>
            ) : (
              t('users.invite')
            )}
          </DialogTitle>
          <DialogDescription className='sr-only'>
            {t('users.invite')}
          </DialogDescription>
        </DialogHeader>

        {result ? (
          <div className='space-y-4'>
            <div className='flex items-center justify-between gap-2 rounded-lg border bg-muted/20 px-3.5 py-2.5 text-xs'>
              <span className='font-mono break-all text-foreground'>
                {result.user.email}
              </span>
              <Badge variant={result.email_sent ? 'success' : 'secondary'}>
                {result.email_sent ? t('users.inviteEmailSent') : t('users.inviteEmailUnavailable')}
              </Badge>
            </div>
            <div className='space-y-3 rounded-lg border p-3.5 text-xs'>
              <div className='flex items-center justify-between gap-2'>
                <div className='min-w-0'>
                  <p className='text-[11px] text-muted-foreground'>{t('users.inviteSignInUrl')}</p>
                  <p className='mt-0.5 truncate font-mono text-foreground'>
                    {signInUrl}
                  </p>
                </div>
                <Button
                  type='button'
                  size='icon-xs'
                  variant='ghost'
                  aria-label={t('users.inviteCopySignIn')}
                  onClick={() => void copyText(signInUrl)}
                >
                  <Copy className='size-3.5' />
                </Button>
              </div>
              <div className='flex items-center justify-between gap-2 border-t pt-3'>
                <div className='min-w-0'>
                  <p className='text-[11px] text-muted-foreground'>
                    {t('users.inviteTemporaryPassword')}
                  </p>
                  <p className='mt-0.5 font-mono font-semibold text-foreground'>
                    {result.temporary_password}
                  </p>
                </div>
                <Button
                  type='button'
                  size='icon-xs'
                  variant='ghost'
                  aria-label={t('users.inviteCopyPassword')}
                  onClick={() => void copyText(result.temporary_password)}
                >
                  <Copy className='size-3.5' />
                </Button>
              </div>
            </div>
            <DialogFooter className='gap-2'>
              <Button
                type='button'
                variant='outline'
                onClick={() =>
                  void copyText(
                    t('users.inviteCredentials', {
                      url: signInUrl,
                      email: result.user.email,
                      password: result.temporary_password,
                    })
                  )
                }
              >
                <Copy className='size-3.5' />
                {t('users.inviteCopyAll')}
              </Button>
              <Button type='button' onClick={onClose}>
                {t('common.done')}
              </Button>
            </DialogFooter>
          </div>
        ) : (
          <form className='space-y-4' onSubmit={(e) => void handleSubmit(e)}>
            <div className='space-y-2'>
              <Label htmlFor='invite-email'>{t('users.email')}</Label>
              <Input
                id='invite-email'
                name='email'
                type='email'
                autoComplete='off'
                spellCheck={false}
                required
                disabled={submitting}
                value={email}
                onChange={(event) => setEmail(event.target.value)}
                maxLength={254}
              />
            </div>
            <div className='space-y-2'>
              <Label htmlFor='invite-display-name'>
                {t('users.username')}
              </Label>
              <Input
                id='invite-display-name'
                name='display_name'
                autoComplete='off'
                placeholder={t('users.inviteNamePlaceholder')}
                disabled={submitting}
                value={displayName}
                onChange={(event) => setDisplayName(event.target.value)}
                maxLength={160}
              />
            </div>
            <div className='space-y-2'>
              <Label htmlFor='invite-notes'>{t('users.notes')}</Label>
              <Textarea
                id='invite-notes'
                name='notes'
                disabled={submitting}
                value={notes}
                onChange={(event) => setNotes(event.target.value)}
                maxLength={1000}
                className='min-h-24'
              />
            </div>
            <DialogFooter>
              <Button
                type='button'
                variant='outline'
                disabled={submitting}
                onClick={onClose}
              >
                {t('common.cancel')}
              </Button>
              <Button type='submit' disabled={submitting || !email.trim()}>
                {submitting ? (
                  <Loader2 className='size-4 animate-spin' aria-hidden='true' />
                ) : (
                  <Send className='size-4' aria-hidden='true' />
                )}
                {t('users.send_invite')}
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}
