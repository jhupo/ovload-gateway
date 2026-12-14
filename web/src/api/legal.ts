import { z } from 'zod'
import { apiRequest } from './client'
import { ApiError } from './errors'
import { legalSectionSchema as sectionSchema } from './legal-section'

export const legalLocaleSchema = z.enum(['zh', 'en'])
export type LegalLocale = z.infer<typeof legalLocaleSchema>
export const legalSlugSchema = z.string().max(80).regex(/^[a-z0-9][a-z0-9_-]*$/)
export const legalReleaseIdSchema = z.uuid()
export const legalCategorySchema = z.enum(['terms', 'usage-policy', 'supported-regions', 'service-specific'])
export type LegalCategory = z.infer<typeof legalCategorySchema>

const dateSchema = z.iso.datetime({ offset: true })
const versionSchema = z.string().max(40).regex(/^[a-z0-9][a-z0-9_.+-]*$/i)
const summarySchema = z.object({
  slug: legalSlugSchema,
  category: legalCategorySchema,
  release_id: legalReleaseIdSchema,
  version: versionSchema,
  title: z.string().min(1),
  published_at: dateSchema,
  effective_at: dateSchema,
})
const releaseSchema = summarySchema.extend({
  locale: legalLocaleSchema,
  sections: z.array(sectionSchema),
})
const revisionSchema = z.number().int().nonnegative()
const catalogSchema = z.object({ revision: revisionSchema, items: z.array(summarySchema) })
const historySchema = z.object({ items: z.array(summarySchema), next_cursor: legalReleaseIdSchema.nullable() })
const searchEntrySchema = z.object({
  slug: summarySchema.shape.slug,
  release_id: summarySchema.shape.release_id,
  title: summarySchema.shape.title,
  section_id: sectionSchema.shape.id,
  section_title: sectionSchema.shape.title,
  text: z.string(),
})
const searchSchema = z.object({ revision: revisionSchema, items: z.array(searchEntrySchema) })

export type LegalReleaseSummary = z.infer<typeof summarySchema>
export type { LegalSection } from './legal-section'
export type LegalRelease = z.infer<typeof releaseSchema>
export type LegalSearchEntry = z.infer<typeof searchEntrySchema>

async function getLegal<T>(schema: z.ZodType<T>, path: string, locale: LegalLocale, signal?: AbortSignal, cursor?: string) {
  const search = new URLSearchParams({ lang: locale })
  if (cursor) search.set('cursor', cursor)
  const { data } = await apiRequest<unknown>('customer', `${path}?${search}`, { public: true, publicCache: true, signal })
  const decoded = schema.safeParse(data)
  if (!decoded.success) throw new ApiError(503, 'identity.unavailable', 'Invalid legal document response')
  return decoded.data
}

function versionPath(slug: string, releaseId?: string) {
  const versions = `/legal/documents/${encodeURIComponent(slug)}/versions`
  return releaseId ? `${versions}/${encodeURIComponent(releaseId)}` : versions
}

export const legalApi = {
  catalog: (locale: LegalLocale, signal?: AbortSignal) =>
    getLegal(catalogSchema, '/legal/documents', locale, signal),
  release: (slug: string, releaseId: string, locale: LegalLocale, signal?: AbortSignal) =>
    getLegal(releaseSchema, versionPath(slug, releaseId), locale, signal),
  history: (slug: string, locale: LegalLocale, cursor?: string, signal?: AbortSignal) =>
    getLegal(historySchema, versionPath(slug), locale, signal, cursor),
  search: (locale: LegalLocale, signal?: AbortSignal) =>
    getLegal(searchSchema, '/legal/search-index', locale, signal),
}
