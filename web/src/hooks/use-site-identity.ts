import { useQuery, type QueryClient } from '@tanstack/react-query'
import { siteSettingsApi, type SiteSettings } from '@/api/site-settings'

const siteIdentityKey = ['site-settings', 'public'] as const
const SITE_IDENTITY_CACHE_KEY = 'ovload.site-identity.v1'

function readCachedSiteIdentity(): SiteSettings | undefined {
  try {
    const raw = localStorage.getItem(SITE_IDENTITY_CACHE_KEY)
    if (!raw) return undefined
    const parsed = JSON.parse(raw) as Partial<SiteSettings>
    if (typeof parsed?.name === 'string' && typeof parsed?.revision === 'number') {
      return parsed as SiteSettings
    }
  } catch {
    /* ignore storage errors */
  }
  return undefined
}

function writeCachedSiteIdentity(value: SiteSettings) {
  try {
    localStorage.setItem(SITE_IDENTITY_CACHE_KEY, JSON.stringify(value))
  } catch {
    /* ignore storage errors */
  }
}

export function publishSiteIdentity(client: QueryClient, value: SiteSettings) {
  client.setQueryData<SiteSettings>(siteIdentityKey, (previous) => {
    const next =
      previous && previous.revision > value.revision ? previous : value
    writeCachedSiteIdentity(next)
    return next
  })
}

export function useSiteIdentity() {
  return useQuery({
    queryKey: siteIdentityKey,
    queryFn: async ({ signal, client }) => {
      const value = await siteSettingsApi.publicLoad(signal)
      const latest = client.getQueryData<SiteSettings>(siteIdentityKey)
      const next =
        latest && latest.revision > value.revision ? latest : value
      writeCachedSiteIdentity(next)
      return next
    },
    initialData: readCachedSiteIdentity,
    initialDataUpdatedAt: 0,
    staleTime: 60_000,
    retry: false,
    refetchOnWindowFocus: true,
  })
}
