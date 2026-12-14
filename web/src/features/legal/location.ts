import { z } from 'zod'
import { legalLocaleSchema, type LegalLocale } from '@/api/legal'

const authOriginSchema = z.enum(['sign-in', 'sign-up'])

export type LegalLocationSearch = {
  lang?: z.infer<typeof legalLocaleSchema>
  from?: z.infer<typeof authOriginSchema>
}

export function validateLegalSearch(search: Record<string, unknown>): LegalLocationSearch {
  return {
    lang: legalLocaleSchema.safeParse(search.lang).data,
    from: authOriginSchema.safeParse(search.from).data,
  }
}

export function resolveLegalLocale(locale: LegalLocale | undefined, appLanguage: string | undefined): LegalLocale {
  return locale ?? (appLanguage?.startsWith('zh') ? 'zh' : 'en')
}
