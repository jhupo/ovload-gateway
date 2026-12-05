import { useEffect, useRef, useState, type FormEvent } from 'react'
import { ArrowLeft, Check } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { HumanVerification } from '@/features/auth/human-verification'
import { apiRequest } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'

export function EmailVerification({
  email,
  onBack,
}: {
  email?: string
  onBack: () => void
}) {
  const { t } = useTranslation()
  const input = useRef<HTMLInputElement>(null)
  const [token, setToken] = useState('')
  const [pending, setPending] = useState(false)
  const [invalid, setInvalid] = useState(false)
  const [address, setAddress] = useState(email ?? '')
  const [notice, setNotice] = useState('')
  const [cooldown, setCooldown] = useState(0)
  useEffect(() => {
    if (!cooldown) return
    const timer = setTimeout(() => setCooldown(value => Math.max(0, value - 1)), 1000)
    return () => clearTimeout(timer)
  }, [cooldown])
  async function resend() {
    setPending(true)
    try {
      await apiRequest('customer', '/auth/email-verification-requests', { method: 'POST', public: true, body: { email: address.trim() } })
      setNotice(t('customerAccess.accepted'))
      setCooldown(60)
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setPending(false)
    }
  }
  async function verify(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!/^[A-Za-z0-9_-]{43}$/.test(token)) {
      setInvalid(true)
      input.current?.focus()
      toast.error(t('identity.invalidToken'))
      return
    }
    setPending(true)
    try {
      await apiRequest('customer', '/auth/registrations/verify', {
        method: 'POST',
        public: true,
        body: { token },
      })
      setToken('')
      toast.success(t('identity.emailVerified'))
      onBack()
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setPending(false)
    }
  }
  return (
    <form noValidate onSubmit={verify} className='auth-step grid gap-6'>
      <div className='text-center'>
        <h1 className='text-lg font-semibold'>{t('auth.verify_email')}</h1>
        {email && (
          <p className='text-sm break-all text-muted-foreground'>{email}</p>
        )}
      </div>
      <div className='space-y-2'>
        <Label htmlFor='registration-token'>{t('identity.token')}</Label>
        <Input
          ref={input}
          id='registration-token'
          value={token}
          aria-invalid={invalid}
          autoComplete='off'
          onChange={(e) => {
            setToken(e.target.value)
            setInvalid(false)
          }}
        />
      </div>
      <Button
        type='submit'
        className='auth-submit h-11 w-full'
        disabled={pending}
      >
        <Check className='size-4' aria-hidden='true' />
        {t('identity.verify')}
      </Button>
      {!email && <Input type='email' autoComplete='email' aria-label={t('identity.email')} value={address} onChange={e => setAddress(e.target.value)} />}
      <HumanVerification />
      <Button type='button' variant='outline' disabled={pending || cooldown > 0 || !address.trim()} onClick={() => void resend()}>{t('customerAccess.resend')}{cooldown > 0 && ' (' + cooldown + 's)'}</Button>
      {notice && <p role='status'>{notice}</p>}
      <Button type='button' variant='ghost' onClick={onBack} disabled={pending}>
        <ArrowLeft className='size-4' aria-hidden='true' />
        {t('auth.back_to_registration')}
      </Button>
    </form>
  )
}
