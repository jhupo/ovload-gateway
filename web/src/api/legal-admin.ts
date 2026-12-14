import { z } from 'zod'
import { apiRequest } from './client'
import { ApiError } from './errors'
import { legalLocaleSchema } from './legal'

const localized = z.object({ zh: z.string(), en: z.string() })
const revision = z.number().int().nonnegative()
const slug = z.string().regex(/^[a-z0-9]+(?:-[a-z0-9]+)*$/)
export const legalCategory = z.enum([
  'terms', 'usage-policy', 'supported-regions', 'service-specific',
])
const draft = z.object({
  revision,
  category: legalCategory,
  position: z.number().int(),
  version: z.string(),
  titles: localized,
  sections: z.array(z.object({
    id: z.string(),
    level: z.union([z.literal(2), z.literal(3)]),
    titles: localized,
    markdown: localized,
  })),
})
const document = z.object({
  slug,
  category: legalCategory,
  position: z.number().int(),
  current_release_id: z.uuid().nullable(),
  current_version: z.string().nullable(),
  draft: draft.nullable(),
})
const catalog = z.object({
  revision,
  required_slugs: z.array(slug),
  items: z.array(document),
})
const publication = z.object({
  id: z.uuid(),
  status: z.enum(['pending', 'rendering', 'published', 'failed']),
  error: z.string().nullable(),
})
const acceptances = z.object({
  next_cursor: z.string().nullable(),
  items: z.array(z.object({
    id: z.uuid(),
    user_id: z.uuid(),
    set_id: z.uuid().nullable(),
    locale: legalLocaleSchema.nullable(),
    legacy_revision: revision.nullable(),
    event: z.string(),
    accepted_at: z.iso.datetime({ offset: true }),
  })),
})

export type LegalDraft = z.infer<typeof draft>
export type LegalDraftInput = Omit<LegalDraft, 'revision'> &
  Pick<LegalDocument, 'category' | 'position'>
export type LegalDocument = z.infer<typeof document>
export type LegalCatalog = z.infer<typeof catalog>
type PublishInput = { drafts: { slug: string; revision: number }[]; required_slugs: string[] }

async function request<T>(
  schema: z.ZodType<T>,
  path: string,
  options?: Parameters<typeof apiRequest>[2]
) {
  const { data } = await apiRequest<unknown>('management', `/legal${path}`, options)
  const parsed = schema.safeParse(data)
  if (!parsed.success)
    throw new ApiError(503, 'identity.unavailable', 'Invalid legal settings response')
  return parsed.data
}

function draftPath(name: string) {
  return `/documents/${encodeURIComponent(name)}/draft`
}

export const legalAdminApi = {
  catalog: (signal?: AbortSignal) => request(catalog, '/documents', { signal }),
  saveDraft: (name: string, revision: number, body: LegalDraftInput) =>
    request(draft, draftPath(name), { method: 'PUT', revision: `"${revision}"`, body }),
  discardDraft: (name: string, revision: number) =>
    apiRequest('management', `/legal${draftPath(name)}`, { method: 'DELETE', revision }),
  publish: (revision: number, idempotencyKey: string, body: PublishInput) =>
    request(publication, '/publications', { method: 'POST', revision: `"${revision}"`, idempotencyKey, body }),
  publication: (id: string, signal?: AbortSignal) =>
    request(publication, `/publications/${encodeURIComponent(id)}`, { signal }),
  acceptances: (cursor?: string, signal?: AbortSignal) =>
    request(acceptances, cursor ? `/acceptances?cursor=${encodeURIComponent(cursor)}` : '/acceptances', { signal }),
}
