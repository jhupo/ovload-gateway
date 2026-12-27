import { useNavigate, useRouter } from '@tanstack/react-router'
import { managementHomePath } from '@/lib/route-authority'
import { useIdentitySession } from '@/stores/identity-session'

const authPaths = new Set(['/', '/sign-in', '/sign-up', '/forgot-password', '/otp'])

function isAuthPath(path: string) {
  return authPaths.has(path.replace(/\/$/, '') || '/')
}

function hasSafeReferrer() {
  if (!document.referrer) return true
  try {
    const referrer = new URL(document.referrer)
    return referrer.origin === window.location.origin && !isAuthPath(referrer.pathname)
  } catch {
    return false
  }
}

export function homePathForSession(): '/user/dashboard' | '/sign-in' | ReturnType<typeof managementHomePath> {
  const session = useIdentitySession.getState().session
  if (session?.audience === 'customer') return '/user/dashboard'
  if (session?.audience === 'management') return managementHomePath()
  return '/sign-in'
}

export function useErrorNavigation() {
  const navigate = useNavigate()
  const { history } = useRouter()
  const goHome = () => navigate({ to: homePathForSession(), replace: true })
  const goBack = () => {
    if (
      window.history.length > 1 &&
      history.canGoBack() &&
      !isAuthPath(history.location.pathname) &&
      hasSafeReferrer()
    ) {
      history.go(-1)
    } else {
      void goHome()
    }
  }
  return { goHome, goBack }
}
