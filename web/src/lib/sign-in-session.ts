import { redirect } from '@tanstack/react-router'
import { restoreBrowserSession, useIdentitySession } from '@/stores/identity-session'
import { pendingDatabaseRestore } from '@/lib/database-restore'
import { managementHomePath } from './route-authority'

export function validateReturnLocation(value: unknown) {
  if (
    typeof value !== 'string' ||
    value.length > 2048 ||
    !value.startsWith('/') ||
    value.startsWith('//') ||
    value.includes('\\') ||
    Array.from(value).some((character) => {
      const code = character.charCodeAt(0)
      return code <= 32 || code === 127
    })
  ) return undefined
  const origin = 'https://workspace.invalid'
  const target = new URL(value, origin)
  const path = target.pathname.replace(/\/$/, '') || '/'
  if (
    target.origin !== origin ||
    target.pathname.startsWith('//') ||
    ['/', '/sign-in', '/sign-up', '/forgot-password', '/otp'].includes(path)
  ) return undefined
  return target.pathname + target.search + target.hash
}

export function returnLocation(value: unknown, audience: 'customer' | 'management') {
  const target = validateReturnLocation(value)
  if (!target) return undefined
  const path = target.split(/[?#]/, 1)[0].replace(/\/$/, '')
  const customer = path === '/user' || path.startsWith('/user/')
  return customer === (audience === 'customer') ? target : undefined
}

export async function redirectSignedIn(returnTo?: string) {
  if (pendingDatabaseRestore()) return
  const existing = useIdentitySession.getState().session
  const session = existing ?? await restoreBrowserSession()
  if (session) {
    const destination = returnLocation(returnTo, session.audience)
    if (destination) throw redirect({ href: destination, replace: true })
    throw redirect({
      to:
        session.audience === 'customer'
          ? '/user/dashboard'
          : managementHomePath(),
      replace: true,
    })
  }
}
