import { useId, useState } from 'react'
import { ArrowDown, ArrowUp, Eye, Plus, Save, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { legalCategory, type LegalDraftInput } from '@/api/legal-admin'
import type { LegalLocale } from '@/api/legal'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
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
  const baseId = useId()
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
    <form className='space-y-4 rounded-xl border p-4' onSubmit={(event) => {
      event.preventDefault()
      if (complete && dirty && !busy) onSave()
    }}>
      <h2 className='text-lg font-semibold'>{t('legalSettings.editor')}</h2>
      <fieldset disabled={busy} className='min-w-0 space-y-4'>
        <div className='grid gap-3 sm:grid-cols-2'>
          <label className='grid gap-1.5 text-sm'>{t('legalSettings.slug')}
            <Input required maxLength={80} readOnly={!editor.canRename} value={editor.slug}
              onChange={(event) => onChange({ ...editor, slug: event.target.value })} />
          </label>
          <label className='grid gap-1.5 text-sm'>{t('legalSettings.version')}
            <Input required maxLength={40} value={draft.version}
              onChange={(event) => patch({ version: event.target.value })} />
          </label>
          <label className='grid gap-1.5 text-sm'>{t('legalSettings.category')}
            <select className='h-9 rounded-md border bg-background px-2' value={draft.category}
              onChange={(event) => {
                const category = legalCategory.safeParse(event.target.value)
                if (category.success) patch({ category: category.data })
              }}>
              {legalCategory.options.map((category) =>
                <option key={category} value={category}>{t(`legalSettings.categories.${category}`)}</option>
              )}
            </select>
          </label>
          <label className='grid gap-1.5 text-sm'>{t('legalSettings.position')}
            <Input type='number' min={0} max={1000} required value={Number.isNaN(draft.position) ? '' : draft.position}
              onChange={(event) => patch({ position: event.target.valueAsNumber })} />
          </label>
        </div>
        <div className='flex flex-wrap gap-2'>
          {(['zh', 'en'] as const).map((language) => (
            <Button key={language} type='button' variant={locale === language ? 'secondary' : 'outline'}
              aria-pressed={locale === language} onClick={() => setLocale(language)}>
              {language === 'zh' ? '简体中文' : 'English'}
            </Button>
          ))}
          <Button type='button' variant='outline' aria-pressed={preview} onClick={() => setPreview(!preview)}>
            <Eye aria-hidden='true' />{t('legalSettings.preview')}
          </Button>
        </div>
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
            <label className='grid gap-1.5 text-sm'>{t('legalSettings.documentTitle')}
              <Input required value={draft.titles[locale]}
                onChange={(event) => patch({ titles: { ...draft.titles, [locale]: event.target.value } })} />
            </label>
            {draft.sections.map((section, index) => (
              <fieldset key={section.id} className='min-w-0 space-y-3 rounded-lg border p-3'>
                <legend className='px-1 text-sm font-medium'>
                  {t('legalSettings.section', { number: index + 1 })}
                </legend>
                <div className='flex flex-wrap items-center gap-2'>
                  <Label htmlFor={`${baseId}-${section.id}-level`}>{t('legalSettings.level')}</Label>
                  <select id={`${baseId}-${section.id}-level`} className='h-9 rounded-md border bg-background px-2'
                    value={section.level} onChange={(event) => updateSection(index, { level: event.target.value === '3' ? 3 : 2 })}>
                    <option value='2'>{t('legalSettings.heading')}</option>
                    <option value='3'>{t('legalSettings.subheading')}</option>
                  </select>
                  <div className='ms-auto flex gap-1'>
                    <Button type='button' size='icon' variant='ghost' disabled={index === 0}
                      aria-label={t('legalSettings.moveUp')} onClick={() => moveSection(index, -1)}><ArrowUp /></Button>
                    <Button type='button' size='icon' variant='ghost' disabled={index === draft.sections.length - 1}
                      aria-label={t('legalSettings.moveDown')} onClick={() => moveSection(index, 1)}><ArrowDown /></Button>
                    <Button type='button' size='icon' variant='ghost'
                      aria-label={t('legalSettings.removeSection')}
                      onClick={() => patch({ sections: draft.sections.filter((_, i) => index !== i) })}><Trash2 /></Button>
                  </div>
                </div>
                <label className='grid gap-1.5 text-sm'>{t('legalSettings.sectionTitle')}
                  <Input required value={section.titles[locale]}
                    onChange={(event) => updateSection(index, { titles: { ...section.titles, [locale]: event.target.value } })} />
                </label>
                <label className='grid gap-1.5 text-sm'>{t('legalSettings.markdown')}
                  <Textarea required rows={6} value={section.markdown[locale]}
                    onChange={(event) => updateSection(index, { markdown: { ...section.markdown, [locale]: event.target.value } })} />
                </label>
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
        {!complete && <p className='text-sm text-muted-foreground'>{t('legalSettings.completeDraft')}</p>}
        <div className='flex flex-wrap gap-2'>
          <Button type='submit' disabled={!complete || !dirty}>
            <Save aria-hidden='true' />{t('generalSettings.save')}
          </Button>
          {editor.revision > 0 && (
            <Button type='button' variant='outline' onClick={() => setDiscard(true)}>{t('legalSettings.discardDraft')}</Button>
          )}
        </div>
      </fieldset>
      <ConfirmDialog open={discard} onOpenChange={setDiscard} destructive
        title={t('legalSettings.discardDraft')} desc={t('legalSettings.discardDescription')}
        handleConfirm={() => { setDiscard(false); onDiscard() }} />
    </form>
  )
}
