import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { ApiError } from '@/api/errors'
import { sessionPort } from '@/api/session-port'
import { installStepUpHandler } from '@/api/step-up'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'

type PendingVerification = {
  sessionId: string
  promise: Promise<void>
  resolve: () => void
  reject: (error: Error) => void
}

function stepUpCopy(t: (key: string) => string) {
  const key = (name: string) => t('securityAuthentication.stepUp.' + name)
  return {
    expired: key('expired'),
    changed: key('changed'),
    cancelled: key('cancelled'),
    failed: key('failed'),
    networkError: key('networkError'),
    genericFailed: key('genericFailed'),
    title: key('title'),
    description: key('description'),
    passwordLabel: key('passwordLabel'),
    submit: key('submit'),
  }
}
/** Owns sensitive-operation verification UI; the transport only sees a handler. */
export function StepUpProvider({ children }: { children: ReactNode }) {
  const { t } = useTranslation()
  const copy = stepUpCopy(t)
  const [open, setOpen] = useState(false)
  const [password, setPassword] = useState('')
  const [busy, setBusy] = useState(false)
  const pending = useRef<PendingVerification | null>(null)

  useEffect(() => {
    const uninstall = installStepUpHandler(() => {
      const currentCopy = stepUpCopy(t)
      const session = sessionPort().getSession()
      if (session?.audience !== 'management' || !session.csrf_token)
        return Promise.reject(
          new ApiError(401, 'identity.unauthorized', currentCopy.expired)
        )
      if (pending.current?.sessionId === session.id)
        return pending.current.promise
      pending.current?.reject(new Error(currentCopy.changed))
      let completion!: Pick<PendingVerification, 'resolve' | 'reject'>
      const promise = new Promise<void>((resolve, reject) => {
        completion = { resolve, reject }
      })
      pending.current = { sessionId: session.id, promise, ...completion }
      setPassword('')
      setOpen(true)
      return promise
    })
    return () => {
      uninstall()
      pending.current?.reject(new Error(stepUpCopy(t).cancelled))
      pending.current = null
    }
  }, [t])

  const close = (error?: Error) => {
    const request = pending.current
    pending.current = null
    setOpen(false)
    setPassword('')
    if (!request) return
    if (error) request.reject(error)
    else request.resolve()
  }

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (busy) return
    const session = sessionPort().getSession()
    const request = pending.current
    if (!request || session?.id !== request.sessionId || !session.csrf_token) {
      close(new Error(copy.changed))
      return
    }
    setBusy(true)
    try {
      const response = await fetch('/api/admin/v1/auth/step-up', {
        method: 'POST',
        credentials: 'include',
        signal: AbortSignal.timeout(15_000),
        headers: {
          'Content-Type': 'application/json',
          'X-CSRF-Token': session.csrf_token,
        },
        body: JSON.stringify({ password }),
      })
      if (pending.current !== request) return
      if (sessionPort().getSession()?.id !== request.sessionId) {
        close(new Error(copy.changed))
        return
      }
      if (response.status === 401) {
        sessionPort().invalidateSession(session.id)
        close(new ApiError(401, 'identity.unauthorized', copy.expired))
        return
      }
      if (!response.ok) throw new Error(copy.failed)
      close()
    } catch (error) {
      if (pending.current !== request) return
      toast.error(
        error instanceof TypeError
          ? copy.networkError
          : error instanceof Error
            ? error.message
            : copy.genericFailed,
        { id: 'security-step-up' }
      )
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      {children}
      <Dialog
        open={open}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && !busy) close(new Error(copy.cancelled))
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{copy.title}</DialogTitle>
            <DialogDescription>{copy.description}</DialogDescription>
          </DialogHeader>
          <form className='space-y-4' onSubmit={submit}>
            <div className='space-y-1.5'>
              <Label htmlFor='step-up-password'>{copy.passwordLabel}</Label>
              <Input
                id='step-up-password'
                aria-label={copy.passwordLabel}
                type='password'
                autoComplete='current-password'
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                disabled={busy}
                autoFocus
                required
              />
            </div>
            <Button disabled={busy}>{copy.submit}</Button>
          </form>
        </DialogContent>
      </Dialog>
    </>
  )
}
