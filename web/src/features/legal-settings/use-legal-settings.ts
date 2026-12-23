import { useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { ApiError } from '@/api/errors'
import { legalApi } from '@/api/legal'
import { legalAdminApi, type LegalDocument, type LegalDraftInput } from '@/api/legal-admin'
import { useIdentitySession } from '@/stores/identity-session'
import { markdownToSections, sectionsToMarkdown } from './markdown'

export const legalDocumentLimit = 10
const locales = ['zh', 'en'] as const
const slugPattern = /^[a-z0-9]+(?:-[a-z0-9]+)*$/
const publicationTimeout = 120_000
const encoder = new TextEncoder()

export type LegalCardDraft = {
  id: string
  slug: string
  category?: LegalDraftInput['category']
  position?: number
  titles: LegalDraftInput['titles']
  markdown: LegalDraftInput['titles']
  currentReleaseId: string | null
  draftRevision: number
  needsLocalization?: boolean
}

type Form = { items: LegalCardDraft[]; requiredIds: string[] }
type CardErrors = Partial<Record<'slug' | 'title' | 'markdown', string>>

function validSlug(slug: string) {
  return slug.length <= 80 && slugPattern.test(slug)
}

async function loadCard(doc: LegalDocument, signal: AbortSignal): Promise<LegalCardDraft> {
  const base = {
    id: doc.slug,
    slug: doc.slug,
    category: doc.draft?.category ?? doc.category,
    position: doc.draft?.position ?? doc.position,
    currentReleaseId: doc.current_release_id,
    draftRevision: doc.draft?.revision ?? 0,
  }
  if (doc.draft) {
    const { titles, sections } = doc.draft
    const markdown = (locale: (typeof locales)[number]) => sectionsToMarkdown(
      sections.filter((section) => section.markdown[locale].trim()).map((section) => ({
        level: section.level,
        title: section.titles[locale],
        markdown: section.markdown[locale],
      }))
    )
    return {
      ...base,
      titles,
      markdown: { zh: markdown('zh'), en: markdown('en') },
      needsLocalization: locales.some((locale) => !titles[locale].trim() || sections.some(
        (section) => !section.titles[locale].trim() || !section.markdown[locale].trim()
      )),
    }
  }
  if (!doc.current_release_id) throw new Error('Missing legal document content')
  const releaseId = doc.current_release_id
  const [zh, en] = await Promise.all(locales.map((locale) => (
    legalApi.release(doc.slug, releaseId, locale, signal)
  )))
  return {
    ...base,
    titles: { zh: zh.title, en: en.title },
    markdown: { zh: sectionsToMarkdown(zh.sections), en: sectionsToMarkdown(en.sections) },
  }
}

function category(slug: string): LegalDraftInput['category'] {
  return slug === 'terms' || slug === 'usage-policy' || slug === 'supported-regions'
    ? slug : 'service-specific'
}

function prepareDraft(item: LegalCardDraft, items: LegalCardDraft[], position: number) {
  const errors: CardErrors = {}
  if (!validSlug(item.slug)) errors.slug = 'invalidSlug'
  else if (items.some((other) => other.id !== item.id && other.slug === item.slug)) {
    errors.slug = 'duplicateSlug'
  }
  const zhTitle = item.titles.zh.trim()
  const enTitle = item.titles.en.trim()
  const titles = { zh: zhTitle || enTitle, en: enTitle || zhTitle }
  const validTitle = (title: string) => !!title && encoder.encode(title).length <= 240 && !/\p{Cc}/u.test(title)
  if (!locales.every((locale) => validTitle(titles[locale]))) errors.title = 'invalidTitle'

  const zh = item.markdown.zh.trim() ? markdownToSections(item.markdown.zh, titles.zh) : []
  const en = item.markdown.en.trim() ? markdownToSections(item.markdown.en, titles.en) : []
  const sections: LegalDraftInput['sections'] = Array.from(
    { length: Math.max(zh.length, en.length) }, (_, i) => {
      const left = zh[i] ?? en[i]
      const right = en[i] ?? left
      return {
        id: `section-${i + 1}`,
        level: left.level,
        titles: { zh: left.title, en: right.title },
        markdown: { zh: left.markdown, en: right.markdown },
      }
    }
  )
  if (!sections.length || sections.length > 120 ||
    (item.markdown.zh.trim() && !zh.length) || (item.markdown.en.trim() && !en.length) ||
    !locales.every((locale) => {
      const body = sections.map((section) => section.markdown[locale]).join('')
      return encoder.encode(body).length <= 64_000 &&
        !/\p{Cc}/u.test(body.replace(/[\r\n\t]/g, '')) &&
        sections.every((section) => validTitle(section.titles[locale]))
    })) errors.markdown = 'invalidMarkdown'

  return {
    item,
    errors,
    input: {
      position: item.position ?? position,
      titles,
      sections,
      category: item.category ?? category(item.slug),
    },
  }
}

function sameContent(item: LegalCardDraft, original?: LegalCardDraft) {
  return !!original && item.slug === original.slug && locales.every((locale) => (
    item.titles[locale] === original.titles[locale] && item.markdown[locale] === original.markdown[locale]
  ))
}

export function useLegalSettings(owner: string | undefined, enabled: boolean) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const queryKey = ['legal-admin', owner, 'catalog'] as const
  const catalog = useQuery({
    queryKey,
    enabled: enabled && !!owner,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    queryFn: async ({ signal }) => {
      const result = await legalAdminApi.catalog(signal)
      return {
        revision: result.revision,
        requiredSlugs: result.required_slugs,
        items: await Promise.all(result.items.map((doc) => loadCard(doc, signal))),
      }
    },
  })
  const snapshot = catalog.data
  const [edit, setEdit] = useState<Form>()
  const [errors, setErrors] = useState<Record<string, CardErrors>>({})
  const [issue, setIssue] = useState<'conflict' | 'documentLimit'>()
  const [pending, setPending] = useState(false)
  const [publicationId, setPublicationId] = useState<string>()
  const publishAttemptRef = useRef<{ payload: string; key: string } | null>(null)
  const items = edit?.items ?? snapshot?.items ?? []
  const requiredIds = edit?.requiredIds ?? snapshot?.requiredSlugs ?? []
  const originals = new Map(snapshot?.items.map((item) => [item.id, item]))
  const requiredSlugs = requiredIds.flatMap((id) => {
    const slug = items.find((item) => item.id === id)?.slug
    return slug && validSlug(slug) ? [slug] : []
  })
  const requiredChanged = !!snapshot && (
    snapshot.requiredSlugs.length !== requiredSlugs.length ||
    snapshot.requiredSlugs.some((slug, i) => slug !== requiredSlugs[i])
  )
  const dirty = !!snapshot && !!edit && (
    requiredChanged || items.length !== snapshot.items.length ||
    items.some((item) => !sameContent(item, originals.get(item.id)))
  )
  const canSave = dirty || !!publicationId || items.some((item) => originals.get(item.id)?.draftRevision)

  function reset() {
    setEdit(undefined)
    setErrors({})
    setIssue(undefined)
    publishAttemptRef.current = null
  }

  async function reload() {
    const result = await catalog.refetch()
    if (result.isSuccess) reset()
  }

  function add() {
    if (items.length >= legalDocumentLimit) return
    setEdit({ requiredIds, items: [...items, {
      id: crypto.randomUUID(), slug: '', titles: { zh: '', en: '' },
      markdown: { zh: '', en: '' }, currentReleaseId: null, draftRevision: 0,
    }] })
  }

  function update(item: LegalCardDraft) {
    setEdit({
      items: items.map((current) => current.id === item.id ? item : current),
      requiredIds,
    })
    setErrors((current) => ({ ...current, [item.id]: {} }))
  }

  function remove(item: LegalCardDraft) {
    if (item.currentReleaseId) return
    setEdit({
      items: items.filter(({ id }) => id !== item.id),
      requiredIds: requiredIds.filter((id) => id !== item.id),
    })
  }

  function setRequired(id: string, required: boolean) {
    const target = items.find((item) => item.id === id)
    if (required && (!target || !validSlug(target.slug) || requiredIds.includes(id))) return
    setEdit({
      items,
      requiredIds: required ? [...requiredIds, id] : requiredIds.filter((value) => value !== id),
    })
  }

  async function save() {
    const sameSession = () => useIdentitySession.getState().session?.id === owner
    if (!enabled || !snapshot || !canSave || pending || issue === 'conflict' || !sameSession()) return
    const drafts = publicationId ? [] : items.map((item, i) => prepareDraft(item, items, i))
    setErrors(Object.fromEntries(drafts.map(({ item, errors }) => [item.id, errors])))
    if (items.length > legalDocumentLimit || drafts.some(({ errors }) => Object.keys(errors).length)) {
      if (items.length > legalDocumentLimit) setIssue('documentLimit')
      toast.error(t('legalSettings.invalidDocuments'))
      return
    }
    setIssue(undefined)
    setPending(true)
    const stored = new Map(originals)
    // Record acknowledged writes so retry uses their new revisions without rebasing edits.
    const checkpoint = () => {
      if (sameSession()) client.setQueryData(queryKey, { ...snapshot, items: [...stored.values()] })
    }
    let jobId = publicationId
    try {
      if (!jobId) {
        for (const item of snapshot.items) {
          if (!item.currentReleaseId && item.draftRevision && !items.some(({ id }) => id === item.id)) {
            if (!sameSession()) return
            await legalAdminApi.discardDraft(item.slug, item.draftRevision)
            stored.delete(item.id)
            checkpoint()
          }
        }
        const revisions: Parameters<typeof legalAdminApi.publish>[2]['drafts'] = []
        for (const { item, input } of drafts) {
          const original = stored.get(item.id)
          let revision = original?.draftRevision ?? 0
          if (!sameContent(item, original) || original?.needsLocalization) {
            if (!sameSession()) return
            const result = await legalAdminApi.saveDraft(item.slug, revision, {
              ...input, version: `v${crypto.randomUUID()}`,
            })
            revision = result.revision
            stored.set(item.id, { ...item, draftRevision: revision, needsLocalization: false })
            checkpoint()
          }
          if (revision) revisions.push({ slug: item.slug, revision })
        }
        if (!sameSession()) return
        if (revisions.length || requiredChanged) {
          const body = { drafts: revisions, required_slugs: requiredSlugs }
          const payload = JSON.stringify({ revision: snapshot.revision, body })
          if (publishAttemptRef.current?.payload !== payload) {
            publishAttemptRef.current = { payload, key: crypto.randomUUID() }
          }
          const job = await legalAdminApi.publish(
            snapshot.revision,
            publishAttemptRef.current.key,
            body
          )
          publishAttemptRef.current = null
          jobId = job.id
          setPublicationId(jobId)
        }
      }
      if (jobId) {
        const signal = AbortSignal.timeout(publicationTimeout)
        while (sameSession()) {
          const job = await legalAdminApi.publication(jobId, signal)
          if (job.status === 'published') break
          if (job.status === 'failed') {
            setPublicationId(undefined)
            if (job.error === 'publication_conflict') {
              setIssue('conflict')
            } else {
              toast.error(t(`legalSettings.publicationErrors.${job.error}`, {
                defaultValue: t('legalSettings.publicationErrors.default'),
              }))
            }
            return
          }
          await new Promise((resolve) => setTimeout(resolve, 1500))
          signal.throwIfAborted()
        }
      }
      if (!sameSession()) return
      await Promise.all([
        client.invalidateQueries({ queryKey: ['legal-admin'], refetchType: 'none' }),
        client.invalidateQueries({ queryKey: ['legal'] }),
        client.invalidateQueries({ queryKey: ['registration-policy'] }),
      ])
      await catalog.refetch({ throwOnError: true })
      setPublicationId(undefined)
      reset()
      toast.success(t('generalSettings.saved'))
    } catch (error) {
      if (sameSession()) {
        if (error instanceof ApiError && error.status === 409 && !jobId) {
          publishAttemptRef.current = null
          setIssue('conflict')
        } else {
          toast.error(t('legalSettings.saveFailed'))
        }
      }
    } finally {
      setPending(false)
    }
  }

  return {
    items, requiredIds, requiredSlugs, dirty, pending, canSave, issue, errors,
    loading: catalog.isFetching,
    ready: !!snapshot,
    loadFailed: catalog.isError && !snapshot,
    loadError: catalog.error,
    editingLocked: !!publicationId,
    isPersisted: (id: string) => originals.has(id),
    add, update, remove, setRequired, save, reset, reload,
  }
}
