import { useId, useRef, useState, type ReactNode } from 'react'
import { z } from 'zod'
import { Calendar, Search, Shield } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import {
  keywordRulesSchema,
  retentionRulesSchema,
  responseRulesSchema,
  contentPolicySchema,
  auditErrorKey,
  type AuditDraft,
  type AuditErrors,
} from './audit-draft'
import { Field, Choice } from './audit-fields'

const auditOptionSchemas = {
  policy: z.object({
    prompt: responseRulesSchema,
    content: contentPolicySchema,
  }),
  detection: z.object({ shared: keywordRulesSchema }),
  retention: z.object({
    shared: retentionRulesSchema,
  }),
}

type AuditOptionsKind = keyof typeof auditOptionSchemas

const optionIcons = { policy: Shield, detection: Search, retention: Calendar }
const tabClassName =
  'data-[state=active]:bg-primary data-[state=active]:text-primary-foreground dark:data-[state=active]:bg-primary dark:data-[state=active]:text-primary-foreground'

function OptionsCard({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className='space-y-4 rounded-lg border border-border/70 bg-muted/20 p-4'>
      <h3 className='text-sm font-medium'>{title}</h3>
      {children}
    </section>
  )
}

function InlineToggle({
  label,
  checked,
  onChange,
}: {
  label: string
  checked: boolean
  onChange: (checked: boolean) => void
}) {
  const id = useId()
  return (
    <div className='flex min-w-0 items-center justify-between gap-3'>
      <label htmlFor={id} className='text-sm font-medium'>
        {label}
      </label>
      <SwitchLabeled
        id={id}
        size='sm'
        containedMotion
        checked={checked}
        onCheckedChange={onChange}
      />
    </div>
  )
}

export function AuditOptionsDialog({
  kind,
  value,
  onChange,
  errors: pageErrors = {},
}: {
  kind: AuditOptionsKind
  value: AuditDraft
  onChange: (next: AuditDraft) => void
  errors?: AuditErrors
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t('auditSettings.' + key)
  const schema = auditOptionSchemas[kind]
  const Icon = optionIcons[kind]
  const title = tr(kind)
  const errorId = useId()
  const [open, setOpen] = useState(false)
  const [draft, setDraft] = useState(() => structuredClone(value))
  const [initial, setInitial] = useState(() => structuredClone(value))
  const [stage, setStage] = useState<'prompt' | 'content'>('prompt')
  const [errors, setErrors] = useState<AuditErrors>({})
  const paths = Object.entries(schema.shape).flatMap(([section, fields]) =>
    Object.keys(fields.shape).map((key) => section + '.' + key)
  )
  const pageError = Object.entries(pageErrors).find(([path]) =>
    paths.includes(path)
  )
  const ref = useRef<HTMLFormElement>(null)
  const contentRef = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const patchShared = (next: Partial<AuditDraft['shared']>) => {
    setDraft((current) => ({
      ...current,
      shared: { ...current.shared, ...next },
    }))
    setErrors({})
  }
  const patchStage = (
    section: 'prompt' | 'content',
    next: Partial<AuditDraft['content']>
  ) => {
    setDraft((current) => ({
      ...current,
      [section]: { ...current[section], ...next },
    }))
    setErrors({})
  }
  const updateOpen = (next: boolean) => {
    if (next) {
      setDraft(structuredClone(value))
      setInitial(structuredClone(value))
      setErrors({})
      setStage(pageError?.[0].startsWith('content.') ? 'content' : 'prompt')
      setOpen(true)
    } else if (JSON.stringify(draft) !== JSON.stringify(initial))
      toast.warning(tr('unsavedOptions'), { id: 'audit-' + kind + '-dirty' })
    else setOpen(false)
  }
  function apply() {
    const result = schema.safeParse(draft)
    if (!result.success) {
      setErrors(
        Object.fromEntries(
          result.error.issues.map((issue) => [
            issue.path.join('.'),
            auditErrorKey(issue.message),
          ])
        )
      )
      const first = result.error.issues[0]
      if (kind === 'policy')
        setStage(first.path[0] === 'content' ? 'content' : 'prompt')
      toast.error(tr(auditErrorKey(first.message)), {
        id: 'audit-' + kind + '-validation',
      })
      requestAnimationFrame(() =>
        ref.current
          ?.querySelector<HTMLElement>('[aria-invalid="true"]')
          ?.focus()
      )
      return
    }
    const fields = result.data
    const next = {
      ...value,
      ...('shared' in fields
        ? { shared: { ...value.shared, ...fields.shared } }
        : {}),
      ...('prompt' in fields
        ? {
            prompt: { ...value.prompt, ...fields.prompt },
            content: { ...value.content, ...fields.content },
          }
        : {}),
    }
    onChange(next)
    setOpen(false)
  }
  function responseFields(section: 'prompt' | 'content') {
    const current = draft[section]
    return (
      <div className='space-y-4'>
        <OptionsCard title={tr('basicConfig')}>
          <div className='grid gap-4 sm:grid-cols-2'>
            <Choice
              path={section + '.mode'}
              label={tr('mode')}
              value={current.mode}
              options={['observe', 'block'].map((key) => ({
                value: key,
                label: tr(key),
              }))}
              errors={errors}
              onChange={(mode) =>
                patchStage(section, { mode: mode as AuditDraft['prompt']['mode'] })
              }
            />
            <Choice
              path={section + '.failureAction'}
              label={tr('failureAction')}
              value={current.failureAction}
              options={['block', 'allow'].map((key) => ({
                value: key,
                label: tr('failureActions.' + key),
              }))}
              errors={errors}
              onChange={(failureAction) =>
                patchStage(section, {
                  failureAction: failureAction as AuditDraft['prompt']['failureAction'],
                })
              }
            />
          </div>
        </OptionsCard>
        <OptionsCard title={tr('automationActions')}>
          <div className='grid gap-4 sm:grid-cols-2'>
            {(['emailOnHit', 'autoBan'] as const).map((key) => (
              <InlineToggle
                key={key}
                label={tr(key)}
                checked={current[key]}
                onChange={(next) => patchStage(section, { [key]: next })}
              />
            ))}
          </div>
          <div className='grid gap-4 sm:grid-cols-2'>
            <Field
              path={section + '.banThreshold'}
              label={tr('banThreshold')}
              value={current.banThreshold}
              min={1}
              max={10000}
              errors={errors}
              onChange={(banThreshold) => patchStage(section, { banThreshold })}
            />
            <Field
              path={section + '.violationHours'}
              label={tr('violationHours')}
              value={current.violationHours}
              min={1}
              max={87600}
              errors={errors}
              onChange={(violationHours) => patchStage(section, { violationHours })}
            />
          </div>
        </OptionsCard>
        <OptionsCard title={tr(section === 'prompt' ? 'blockPromptConfig' : 'blockDeliveryConfig')}>
          <div className={section === 'content' ? 'grid gap-4 sm:grid-cols-2' : undefined}>
            <Field
              path={section + '.blockMessage'}
              label={tr('blockMessage')}
              value={current.blockMessage}
              errors={errors}
              placeholder={tr('defaultBlockMessage')}
              onChange={(blockMessage) => patchStage(section, { blockMessage })}
            />
            {section === 'content' && (
              <Choice
                path='content.delivery'
                label={tr('deliveryMode')}
                value={draft.content.delivery}
                options={['buffered', 'observe'].map((key) => ({
                  value: key,
                  label: tr('deliveryModes.' + key),
                }))}
                errors={errors}
                onChange={(delivery) =>
                  patchStage('content', {
                    delivery: delivery as AuditDraft['content']['delivery'],
                  })
                }
              />
            )}
          </div>
        </OptionsCard>
      </div>
    )
  }
  return (
    <>
      <Button
        ref={trigger}
        type='button'
        variant='outline'
        size='sm'
        className='w-full justify-center px-2 has-[>svg]:px-2 sm:w-auto'
        onClick={() => updateOpen(true)}
        data-audit-field={kind}
        aria-invalid={!!pageError}
        aria-describedby={pageError ? errorId : undefined}
      >
        <Icon aria-hidden='true' className='size-4' />
        {title}
      </Button>
      {pageError && (
        <span id={errorId} className='sr-only'>
          {tr(pageError[1])}
        </span>
      )}
      <Dialog open={open} onOpenChange={updateOpen}>
        <DialogContent
          className='flex max-h-[85dvh] flex-col gap-0 overflow-hidden p-0 sm:max-w-xl'
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            trigger.current?.focus()
          }}
        >
          <DialogHeader className='shrink-0 border-b px-6 py-4'>
            <DialogTitle className='flex items-center gap-2'>
              <Icon aria-hidden='true' className='size-4' />
              {title}
            </DialogTitle>
            <DialogDescription className='sr-only'>{title}</DialogDescription>
          </DialogHeader>
          <form
            ref={ref}
            noValidate
            className='flex min-h-0 flex-1 flex-col overflow-hidden'
            onSubmit={(event) => {
              event.preventDefault()
              event.stopPropagation()
              apply()
            }}
          >
            <div
              ref={contentRef}
              className='min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain px-6 py-4'
            >
            {kind === 'policy' ? (
              <Tabs
                value={stage}
                onValueChange={(next) => {
                  setStage(next as 'prompt' | 'content')
                  contentRef.current?.scrollTo({ top: 0 })
                }}
                className='gap-4'
              >
                <TabsList className='grid w-full grid-cols-2' aria-label={title}>
                  <TabsTrigger value='prompt' className={tabClassName}>
                    {tr('input')}
                  </TabsTrigger>
                  <TabsTrigger value='content' className={tabClassName}>
                    {tr('output')}
                  </TabsTrigger>
                </TabsList>
                <TabsContent value='prompt'>
                  {responseFields('prompt')}
                </TabsContent>
                <TabsContent value='content'>
                  {responseFields('content')}
                </TabsContent>
              </Tabs>
            ) : kind === 'detection' ? (
              <OptionsCard title={tr('keywordRulesSection')}>
                <Choice
                  path='shared.keywordMode'
                  label={tr('keywordMode')}
                  value={draft.shared.keywordMode}
                  errors={errors}
                  options={['keyword_only', 'keyword_and_api', 'api_only'].map(
                    (key) => ({ value: key, label: tr('keywordModes.' + key) })
                  )}
                  onChange={(keywordMode) =>
                    patchShared({
                      keywordMode:
                        keywordMode as AuditDraft['shared']['keywordMode'],
                    })
                  }
                />
                <Field
                  path='shared.keywords'
                  label={tr('keywordList')}
                  value={draft.shared.keywords}
                  multiline
                  errors={errors}
                  onChange={(keywords) => patchShared({ keywords })}
                />
              </OptionsCard>
            ) : (
              <OptionsCard title={tr('retentionConfigSection')}>
                <InlineToggle
                  label={tr('recordNonHits')}
                  checked={draft.shared.recordNonHits}
                  onChange={(recordNonHits) => patchShared({ recordNonHits })}
                />
                <Field
                  path={'shared.hitRetentionDays'}
                  label={tr('hitRetentionDays')}
                  value={draft.shared.hitRetentionDays}
                  min={1}
                  max={3650}
                  errors={errors}
                  onChange={(hitRetentionDays) =>
                    patchShared({ hitRetentionDays })
                  }
                />
              </OptionsCard>
            )}
            </div>
            <DialogFooter className='shrink-0 border-t px-6 py-4'>
              <Button
                type='button'
                variant='outline'
                onClick={() => setOpen(false)}
              >
                {t('common.cancel')}
              </Button>
              <Button type='submit'>{tr('applyNode')}</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </>
  )
}

export type AuditCredentials = {
  draft: Record<string, string | null>
  set: (id: string, value: string | null) => void
  has: Record<string, boolean>
  dirty: boolean
}
