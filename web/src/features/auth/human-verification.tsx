import { useEffect, useRef } from 'react'
import { useQuery } from '@tanstack/react-query'
import { z } from 'zod'
import i18n from '@/i18n'
import { toast } from 'sonner'
import { setHumanToken } from '@/lib/human-verification'
import { RequestErrorToast } from '@/components/request-error-toast'

type Turnstile = {
  render: (node: HTMLElement, options: Record<string, unknown>) => string
  remove: (id: string) => void
  reset: (id: string) => void
}
declare global {
  interface Window {
    turnstile?: Turnstile
  }
}
let pending: Promise<void> | undefined
function load() {
  if (window.turnstile) return Promise.resolve()
  if (!pending)
    pending = new Promise<void>((resolve, reject) => {
      const script = document.createElement('script')
      script.src =
        'https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit'
      script.async = true
      script.onload = () => resolve()
      script.onerror = () => {
        pending = undefined
        reject(new Error(i18n.t('auth.verificationScriptFailed')))
      }
      document.head.append(script)
    })
  return pending
}
const securityPolicy = z.object({
  humanVerification: z.boolean(),
  siteKey: z.string(),
})
type SecurityPolicy = z.infer<typeof securityPolicy>

const SECURITY_POLICY_CACHE_KEY = 'ovload.security-policy.v1'

function readCachedSecurityPolicy(): SecurityPolicy | undefined {
  try {
    const raw = localStorage.getItem(SECURITY_POLICY_CACHE_KEY)
    if (!raw) return undefined
    const parsed = securityPolicy.safeParse(JSON.parse(raw))
    return parsed.success ? parsed.data : undefined
  } catch {
    /* ignore storage errors */
  }
  return undefined
}

export function HumanVerification() {
  const ref = useRef<HTMLDivElement>(null)
  const query = useQuery({
    queryKey: ['public-security-policy'],
    queryFn: async ({ signal }) => {
      const r = await fetch('/api/v1/auth/security-policy', {
        cache: 'no-store',
        signal,
      })
      if (!r.ok) throw new Error(i18n.t('auth.verificationPolicyFailed'))
      const result = securityPolicy.safeParse(await r.json().catch(() => null))
      if (!result.success) throw new Error(i18n.t('auth.verificationPolicyFailed'))
      const value = result.data
      try {
        localStorage.setItem(SECURITY_POLICY_CACHE_KEY, JSON.stringify(value))
      } catch {
        /* ignore storage errors */
      }
      return value
    },
    initialData: readCachedSecurityPolicy,
    initialDataUpdatedAt: 0,
    retry: false,
    staleTime: 60_000,
  })
  useEffect(() => {
    if (!query.data?.humanVerification) return
    let disposed = false,
      id: string | undefined
    const reset = () => {
      setHumanToken('')
      if (id) window.turnstile?.reset(id)
    }
    window.addEventListener('ovload-human-reset', reset)
    void load()
      .then(() => {
        if (!disposed && ref.current)
          id = window.turnstile?.render(ref.current, {
            sitekey: query.data.siteKey,
            callback: (value: string) => {
              setHumanToken(value)
            },
            'expired-callback': () => {
              setHumanToken('')
            },
            'error-callback': () => {
              setHumanToken('')
            },
          })
      })
      .catch(() => {
        if (!disposed)
          toast.error(i18n.t('auth.verificationScriptRetry'), {
            id: 'human-verification-script',
          })
      })
    return () => {
      disposed = true
      setHumanToken('')
      window.removeEventListener('ovload-human-reset', reset)
      if (id) window.turnstile?.remove(id)
    }
  }, [query.data])
  return (
    <>
      {query.data?.humanVerification && <div ref={ref} />}
      {query.isError && (
        <RequestErrorToast message={query.error.message} retry={query.refetch} busy={query.isFetching} />
      )}
    </>
  )
}
