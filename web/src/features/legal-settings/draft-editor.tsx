import { useState } from 'react'
import { ArrowDown, ArrowUp, Eye, Plus, Save, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { legalCategory, type LegalDraftInput } from '@/api/legal-admin'
import type { LegalLocale } from '@/api/legal'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Separator } from '@/components/ui/separator'
import { Textarea } from '@/components/ui/textarea'
import { LegalArticle } from '@/features/legal/article'
import '@/features/legal/article.css'

type Editor = {
  slug: string
  revision: number
  draft: LegalDraftInput
  canRename: boolean
  original: string
}

export function createEditor(
  slug: string,
  revision: number,
  draft: LegalDraftInput
): Editor {
  return {
    slug,
    revision,
    draft,
    canRename: !slug,
    original: JSON.stringify({ slug, draft }),
  }
}

export function editorDirty(editor: Editor | null) {
  return !!editor && editor.original !== JSON.stringify({ slug: editor.slug, draft: editor.draft })
}

export function DraftEditor({
  editor,
  dirty,
  onChange,
  onSave,
  onDiscard,
  busy,
}: {
  editor: Editor
  dirty: boolean
  onChange: (editor: Editor) => void
  onSave: () => void
  onDiscard: () => void
  busy: boolean
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`legalSettings.${key}`)
  const [locale, setLocale] = useState<LegalLocale>('zh')
  const [preview, setPreview] = useState(false)
  const [discard, setDiscard] = useState(false)
  const { draft } = editor
  const patch = (next: Partial<LegalDraftInput>) =>
    onChange({ ...editor, draft: { ...draft, ...next } })
  const updateSection = (index: number, update: Partial<LegalDraftInput['sections'][number]>) =>
    patch({ sections: draft.sections.map((section, i) => i === index ? { ...section, ...update } : section) })
  const moveSection = (index: number, delta: number) => {
    const sections = [...draft.sections]
    const [section] = sections.splice(index, 1)
    sections.splice(index + delta, 0, section)
    patch({ sections })
  }
  const validSlug = /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(editor.slug)
  const complete = validSlug && Number.isSafeInteger(draft.position) &&
    draft.position >= 0 && draft.position <= 1000 &&
    /^[A-Za-z0-9][A-Za-z0-9._+-]{0,39}$/.test(draft.version) &&
    !!draft.titles.zh.trim() && !!draft.titles.en.trim() &&
    draft.sections[0]?.level === 2 && draft.sections.every((section) =>
      section.titles.zh.trim() && section.titles.en.trim() &&
      section.markdown.zh.trim() && section.markdown.en.trim()
    )
  return (
    <form aria-label={tr('editor')} className='min-w-0 space-y-4 rounded-lg border p-3 sm:p-4' onSubmit={(event) => {
      event.preventDefault()
      if (complete && dirty && !busy) onSave()
    }}>
      <fieldset disabled={busy} className='min-w-0 space-y-4'>
        <div className='flex flex-wrap items-center justify-between gap-2'>
          <div className='inline-flex gap-1 rounded-md bg-muted p-1' role='group' aria-label={tr('locale')}>
            {(['zh', 'en'] as const).map((language) => (
              <Button key={language} type='button' size='sm' variant={locale === language ? 'outline' : 'ghost'}
                aria-pressed={locale === language} onClick={() => setLocale(language)}>
                {tr(`languages.${language}`)}
              </Button>
            ))}
          </div>
          <div className='flex flex-wrap items-center gap-2'>
            <Button type='button' size='sm' variant={preview ? 'secondary' : 'outline'}
              aria-pressed={preview} onClick={() => setPreview(!preview)}>
              <Eye aria-hidden='true' />{tr('preview')}
            </Button>
            {editor.revision > 0 && (
              <Button type='button' size='icon-sm' variant='outline' onClick={() => setDiscard(true)}
                title={tr('discardDraft')} aria-label={tr('discardDraft')}><Trash2 /></Button>
            )}
            <Button type='submit' size='sm' disabled={!complete || !dirty}>
              <Save aria-hidden='true' />{t('generalSettings.save')}
            </Button>
          </div>
        </div>
        <Separator />
        {preview ? (
          <article className='max-w-prose space-y-4' lang={locale}>
            <h3 className='text-xl font-semibold'>{draft.titles[locale]}</h3>
            <LegalArticle sections={draft.sections.map((section) => ({
              id: section.id,
              level: section.level,
              title: section.titles[locale],
              markdown: section.markdown[locale],
            }))} />
          </article>
        ) : (
          <>
            <div className='grid gap-3 sm:grid-cols-2'>
              <Input required maxLength={80} readOnly={!editor.canRename} value={editor.slug}
                placeholder={tr('slug')} aria-label={tr('slug')}
                onChange={(event) => onChange({ ...editor, slug: event.target.value })} />
              <Input required maxLength={40} value={draft.version} placeholder={tr('version')} aria-label={tr('version')}
                onChange={(event) => patch({ version: event.target.value })} />
              <Select disabled={busy} value={draft.category} onValueChange={(value) => patch({ category: legalCategory.parse(value) })}>
                <SelectTrigger className='w-full min-w-0' aria-label={tr('category')}>
                  <SelectValue placeholder={tr('category')} />
                </SelectTrigger>
                <SelectContent>
                  {legalCategory.options.map((category) => (
                    <SelectItem key={category} value={category}>{tr(`categories.${category}`)}</SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <Input type='number' min={0} max={1000} required value={Number.isNaN(draft.position) ? '' : draft.position}
                placeholder={tr('position')} aria-label={tr('position')}
                onChange={(event) => patch({ position: event.target.valueAsNumber })} />
            </div>
            <Input required value={draft.titles[locale]} placeholder={tr('documentTitle')} aria-label={tr('documentTitle')}
              onChange={(event) => patch({ titles: { ...draft.titles, [locale]: event.target.value } })} />
            {draft.sections.map((section, index) => (
              <fieldset key={section.id} className='min-w-0 space-y-3 rounded-lg border p-3'
                aria-label={t('legalSettings.section', { number: index + 1 })}>
                <div className='flex flex-wrap items-center gap-2'>
                  <Select disabled={busy} value={String(section.level)} onValueChange={(value) => updateSection(index, { level: value === '3' ? 3 : 2 })}>
                    <SelectTrigger aria-label={tr('level')}><SelectValue /></SelectTrigger>
                    <SelectContent>
                      <SelectItem value='2'>{tr('heading')}</SelectItem>
                      <SelectItem value='3'>{tr('subheading')}</SelectItem>
                    </SelectContent>
                  </Select>
                  <Input required className='min-w-0 flex-1 basis-32' value={section.titles[locale]}
                    placeholder={tr('sectionTitle')} aria-label={tr('sectionTitle')}
                    onChange={(event) => updateSection(index, { titles: { ...section.titles, [locale]: event.target.value } })} />
                  <div className='ms-auto flex gap-1'>
                    <Button type='button' size='icon-sm' variant='ghost' disabled={index === 0}
                      title={tr('moveUp')} aria-label={tr('moveUp')} onClick={() => moveSection(index, -1)}><ArrowUp /></Button>
                    <Button type='button' size='icon-sm' variant='ghost' disabled={index === draft.sections.length - 1}
                      title={tr('moveDown')} aria-label={tr('moveDown')} onClick={() => moveSection(index, 1)}><ArrowDown /></Button>
                    <Button type='button' size='icon-sm' variant='ghost'
                      title={tr('removeSection')} aria-label={tr('removeSection')}
                      onClick={() => patch({ sections: draft.sections.filter((_, i) => index !== i) })}><Trash2 /></Button>
                  </div>
                </div>
                <Textarea required rows={6} value={section.markdown[locale]}
                  placeholder={tr('markdown')} aria-label={tr('markdown')}
                  onChange={(event) => updateSection(index, { markdown: { ...section.markdown, [locale]: event.target.value } })} />
              </fieldset>
            ))}
            <Button type='button' variant='outline' onClick={() => patch({ sections: [...draft.sections, {
              id: `section-${crypto.randomUUID()}`, level: 2,
              titles: { zh: '', en: '' }, markdown: { zh: '', en: '' },
            }] })}>
              <Plus aria-hidden='true' />{t('legalSettings.addSection')}
            </Button>
          </>
        )}
      </fieldset>
      <ConfirmDialog open={discard} onOpenChange={setDiscard} destructive
        title={t('legalSettings.discardDraft')} desc={t('legalSettings.discardDescription')}
        handleConfirm={() => { setDiscard(false); onDiscard() }} />
    </form>
  )
}
