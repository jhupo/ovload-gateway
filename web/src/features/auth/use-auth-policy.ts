import { useQuery } from '@tanstack/react-query'
import {
  authSettingsApi,
  type PublicAuthSettings,
} from '@/api/auth-settings'

const AUTH_POLICY_CACHE_KEY = 'ovload.auth-policy.v1'

function readCachedAuthPolicy(): PublicAuthSettings | undefined {
  try {
    const raw = localStorage.getItem(AUTH_POLICY_CACHE_KEY)
    if (!raw) return undefined
    const parsed = JSON.parse(raw) as Partial<PublicAuthSettings>
    if (typeof parsed?.revision === 'number') {
      return parsed as PublicAuthSettings
    }
  } catch {
    /* ignore storage errors */
  }
  return undefined
}

export function useAuthPolicy() {
  return useQuery({
    queryKey: ['registration-policy'],
    queryFn: async ({ signal }) => {
      const value = await authSettingsApi.publicLoad(signal)
      try {
        localStorage.setItem(AUTH_POLICY_CACHE_KEY, JSON.stringify(value))
      } catch {
        /* ignore storage errors */
      }
      return value
    },
    initialData: readCachedAuthPolicy,
    initialDataUpdatedAt: 0,
    staleTime: 60_000,
    retry: false,
  })
}
