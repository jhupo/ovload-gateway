import { infiniteQueryOptions, queryOptions, type QueryClient } from '@tanstack/react-query'
import { legalApi, legalReleaseIdSchema, legalSlugSchema, type LegalLocale, type LegalReleaseSummary } from '@/api/legal'
import i18n from '@/i18n'
import { resolveLegalLocale } from './location'

export const legalQueries = {
  catalog: (locale: LegalLocale) => queryOptions({
    queryKey: ['legal', 'catalog', locale],
    queryFn: ({ signal }) => legalApi.catalog(locale, signal),
    staleTime: 30_000,
  }),
  release: (slug: string, releaseId: string, locale: LegalLocale) => queryOptions({
    queryKey: ['legal', 'release', slug, releaseId, locale],
    queryFn: ({ signal }) => legalApi.release(slug, releaseId, locale, signal),
    staleTime: Infinity,
  }),
  history: (slug: string, locale: LegalLocale) => infiniteQueryOptions({
    queryKey: ['legal', 'history', slug, locale],
    queryFn: ({ pageParam, signal }) => legalApi.history(slug, locale, pageParam, signal),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page) => page.next_cursor ?? undefined,
  }),
  search: (locale: LegalLocale, revision?: number) => queryOptions({
    queryKey: ['legal', 'search', locale, revision],
    queryFn: ({ signal }) => legalApi.search(locale, signal),
    staleTime: 30_000,
  }),
}

type LegalRouteParams = { slug?: string; releaseId?: string; lang?: LegalLocale }

export function isInvalidLegalRoute({ slug, releaseId }: LegalRouteParams) {
  return (slug !== undefined && !legalSlugSchema.safeParse(slug).success) ||
    (releaseId !== undefined && !legalReleaseIdSchema.safeParse(releaseId).success)
}

export function currentLegalDocument(documents: readonly LegalReleaseSummary[], slug?: string) {
  return slug ? documents.find((item) => item.slug === slug) : documents.find((item) => item.category === 'terms') ?? documents[0]
}

export async function loadLegalPage(queryClient: QueryClient, params: LegalRouteParams) {
  if (isInvalidLegalRoute(params)) return

  const { slug, releaseId, lang } = params
  const locale = resolveLegalLocale(lang, i18n.resolvedLanguage)
  const catalog = queryClient.ensureQueryData({ ...legalQueries.catalog(locale), revalidateIfStale: true })

  if (slug && releaseId) {
    await Promise.allSettled([catalog, queryClient.ensureQueryData(legalQueries.release(slug, releaseId, locale))])
    return
  }

  const data = await catalog.catch(() => undefined)
  const current = currentLegalDocument(data?.items ?? [], slug)
  if (current) await queryClient.ensureQueryData(legalQueries.release(current.slug, current.release_id, locale)).catch(() => undefined)
}
