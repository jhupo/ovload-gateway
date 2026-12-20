import { useId, useRef, useState } from 'react'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { ConfigurationSection } from '@/components/configuration-section'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { auditRuleSchema, newAuditRule, auditErrorKey, type AuditDraft, type AuditRule, type AuditErrors } from './audit-draft'
import { Field, Choice, Toggle } from './audit-fields'

type RuleEditor = { stage: 'prompt' | 'content'; rule: AuditRule }

export function AuditRules({
  value,
  onChange,
  errors,
}: {
  value: AuditDraft
  onChange: (next: AuditDraft) => void
  errors: AuditErrors
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t('auditSettings.' + key)
  const id = useId()
  const [editor, setEditor] = useState<RuleEditor | null>(null)
  const [initial, setInitial] = useState<RuleEditor | null>(null)
  const [editorErrors, setEditorErrors] = useState<AuditErrors>({})
  const [removing, setRemoving] = useState<RuleEditor | null>(null)
  const addRef = useRef<HTMLButtonElement>(null)
  const restoreRef = useRef<HTMLButtonElement | null>(null)
  const formRef = useRef<HTMLFormElement>(null)
  const editing =
    !!editor &&
    value[editor.stage].rules.some((rule) => rule.id === editor.rule.id)
  const title = tr(editing ? 'editRule' : 'addRule')
  const rows = (['prompt', 'content'] as const).flatMap((stage) =>
    value[stage].rules.map((rule) => ({ stage, rule }))
  )
  const error = Object.entries(errors).find(
    ([path]) =>
      path.startsWith('prompt.rules') || path.startsWith('content.rules')
  )?.[1]
  function open(next: RuleEditor, trigger: HTMLButtonElement | null) {
    restoreRef.current = trigger
    setEditor(structuredClone(next))
    setInitial(structuredClone(next))
    setEditorErrors({})
  }
  function apply() {
    if (!editor) return
    const parsed = auditRuleSchema.safeParse(editor.rule)
    if (!parsed.success) {
      setEditorErrors(
        Object.fromEntries(
          parsed.error.issues.map((issue) => [
            issue.path.join('.'),
            auditErrorKey(issue.message),
          ])
        )
      )
      toast.error(tr(auditErrorKey(parsed.error.issues[0].message)), {
        id: 'audit-rule-validation',
      })
      requestAnimationFrame(() =>
        formRef.current
          ?.querySelector<HTMLElement>('[aria-invalid="true"]')
          ?.focus()
      )
      return
    }
    if (!editing && value[editor.stage].rules.length >= 20) {
      setEditorErrors({ stage: 'ruleLimit' })
      toast.error(tr('ruleLimit'), { id: 'audit-rule-validation' })
      requestAnimationFrame(() =>
        formRef.current
          ?.querySelector<HTMLElement>('[aria-invalid="true"]')
          ?.focus()
      )
      return
    }
    const rules = editing
      ? value[editor.stage].rules.map((rule) =>
          rule.id === parsed.data.id ? parsed.data : rule
        )
      : [...value[editor.stage].rules, parsed.data]
    onChange({ ...value, [editor.stage]: { ...value[editor.stage], rules } })
    setEditor(null)
  }
  return (
    <>
      <ConfigurationSection
        title={tr('judgmentRules')}
        action={
          <Button
            ref={addRef}
            type='button'
            variant='outline'
            size='sm'
            disabled={rows.length >= 40}
            onClick={(event) =>
              open(
                {
                  stage: value.prompt.rules.length < 20 ? 'prompt' : 'content',
                  rule: newAuditRule(),
                },
                event.currentTarget
              )
            }
          >
            <Plus className='size-4' aria-hidden='true' />
            {tr('addRule')}
          </Button>
        }
      >
        <div
          className='min-w-0 overflow-hidden rounded-lg border'
          tabIndex={-1}
          data-audit-field='rules'
          aria-label={tr('judgmentRules')}
          role='group'
          aria-invalid={!!error}
          aria-describedby={error ? id : undefined}
        >
          <Table aria-label={tr('judgmentRules')}>
            <TableHeader>
              <TableRow>
                <TableHead>{tr('ruleFields.name')}</TableHead>
                <TableHead>{tr('ruleStage')}</TableHead>
                <TableHead>{tr('ruleFields.flagThreshold')}</TableHead>
                <TableHead>{tr('ruleFields.hitThreshold')}</TableHead>
                <TableHead>{tr('enabledColumn')}</TableHead>
                <TableHead rowActions className='w-px'>
                  <span className='sr-only'>{tr('nodeActions')}</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map(({ stage, rule }) => (
                <TableRow key={stage + rule.id}>
                  <TableCell className='max-w-56 truncate' title={rule.name}>
                    {rule.name}
                  </TableCell>
                  <TableCell className='whitespace-nowrap'>
                    {tr(stage === 'prompt' ? 'input' : 'output')}
                  </TableCell>
                  <TableCell className='tabular-nums'>
                    {rule.flagThreshold}%
                  </TableCell>
                  <TableCell className='tabular-nums'>
                    {rule.hitThreshold}%
                  </TableCell>
                  <TableCell>
                    <SwitchLabeled
                      size='sm'
                      containedMotion
                      aria-label={t('auditSettings.toggleRule', {
                        name: rule.name,
                      })}
                      checked={rule.enabled}
                      onCheckedChange={(enabled) =>
                        onChange({
                          ...value,
                          [stage]: {
                            ...value[stage],
                            rules: value[stage].rules.map((item) =>
                              item.id === rule.id ? { ...item, enabled } : item
                            ),
                          },
                        })
                      }
                    />
                  </TableCell>
                  <TableCell rowActions>
                    <div className='inline-flex shrink-0 items-center gap-0.5 align-middle'>
                      <Button
                        type='button'
                        size='icon-sm'
                        variant='ghost'
                        aria-label={t('auditSettings.editNamedRule', {
                          name: rule.name,
                        })}
                        onClick={(event) =>
                          open({ stage, rule }, event.currentTarget)
                        }
                      >
                        <Pencil className='size-4' aria-hidden='true' />
                      </Button>
                      <Button
                        type='button'
                        size='icon-sm'
                        variant='ghost'
                        aria-label={t('auditSettings.deleteNamedRule', {
                          name: rule.name,
                        })}
                        onClick={(event) => {
                          restoreRef.current = event.currentTarget
                          setRemoving({ stage, rule })
                        }}
                      >
                        <Trash2 className='size-4' aria-hidden='true' />
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
              {!rows.length && (
                <TableRow>
                  <TableCell
                    colSpan={6}
                    className='h-20 text-center text-muted-foreground'
                  >
                    <span className='block w-fit sm:mx-auto'>
                      {tr('noRules')}
                    </span>
                  </TableCell>
                </TableRow>
              )}
            </TableBody>
          </Table>
        </div>
        {error && (
          <span id={id} className='sr-only'>
            {tr(error)}
          </span>
        )}
      </ConfigurationSection>
      <Dialog
        open={!!editor}
        onOpenChange={(next) => {
          if (next) return
          if (JSON.stringify(editor) !== JSON.stringify(initial))
            toast.warning(tr('unsavedOptions'), { id: 'audit-rule-dirty' })
          else setEditor(null)
        }}
      >
        <DialogContent
          className='flex max-h-[85dvh] flex-col gap-0 overflow-hidden p-0 sm:max-w-xl'
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            restoreRef.current?.focus()
          }}
        >
          <DialogHeader className='shrink-0 border-b px-6 py-4'>
            <DialogTitle>{title}</DialogTitle>
            <DialogDescription className='sr-only'>{title}</DialogDescription>
          </DialogHeader>
          {editor && (
            <form
              ref={formRef}
              className='@container/audit flex min-h-0 flex-1 flex-col overflow-hidden'
              noValidate
              onSubmit={(event) => {
                event.preventDefault()
                event.stopPropagation()
                apply()
              }}
            >
              <div className='min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain px-6 py-4'>
              {editing ? (
                <Badge variant='secondary'>
                  {tr(editor.stage === 'prompt' ? 'input' : 'output')}
                </Badge>
              ) : (
                <Choice
                  path='stage'
                  label={tr('ruleStage')}
                  value={editor.stage}
                  errors={editorErrors}
                  options={(['prompt', 'content'] as const).map((stage) => ({
                    value: stage,
                    label: tr(stage === 'prompt' ? 'input' : 'output'),
                  }))}
                  onChange={(stage) => {
                    setEditor({
                      ...editor,
                      stage: stage as RuleEditor['stage'],
                    })
                    setEditorErrors({})
                  }}
                />
              )}
              <Toggle
                label={tr('ruleEnabled')}
                checked={editor.rule.enabled}
                onChange={(enabled) =>
                  setEditor({ ...editor, rule: { ...editor.rule, enabled } })
                }
              />
              <div className='grid gap-4 @lg/audit:grid-cols-2'>
                {(
                  [
                    'name',
                    'instructions',
                    'trueCriteria',
                    'falseCriteria',
                    'flagThreshold',
                    'hitThreshold',
                  ] as const
                ).map((key) => (
                  <div
                    key={key}
                    className={
                      ['name', 'instructions'].includes(key)
                        ? '@lg/audit:col-span-2'
                        : undefined
                    }
                  >
                    <Field
                      path={key}
                      label={tr('ruleFields.' + key)}
                      value={editor.rule[key]}
                      errors={editorErrors}
                      multiline={[
                        'instructions',
                        'trueCriteria',
                        'falseCriteria',
                      ].includes(key)}
                      maxLength={key === 'name' ? 80 : 2000}
                      min={key.endsWith('Threshold') ? 0 : undefined}
                      max={100}
                      step='0.01'
                      onChange={(next) => {
                        setEditor({
                          ...editor,
                          rule: { ...editor.rule, [key]: next },
                        })
                        setEditorErrors({})
                      }}
                    />
                  </div>
                ))}
              </div>
              </div>
              <DialogFooter className='shrink-0 border-t px-6 py-4'>
                <Button
                  type='button'
                  variant='outline'
                  onClick={() => setEditor(null)}
                >
                  {t('common.cancel')}
                </Button>
                <Button type='submit'>{tr('applyNode')}</Button>
              </DialogFooter>
            </form>
          )}
        </DialogContent>
      </Dialog>
      <ConfirmDialog
        open={!!removing}
        onOpenChange={(next) => {
          if (!next) {
            setRemoving(null)
            requestAnimationFrame(() => restoreRef.current?.focus())
          }
        }}
        title={tr('deleteRule')}
        desc={removing?.rule.name ?? ''}
        confirmText={t('common.delete')}
        destructive
        handleConfirm={() => {
          if (!removing) return
          const { stage, rule } = removing
          onChange({
            ...value,
            [stage]: {
              ...value[stage],
              rules: value[stage].rules.filter((item) => item.id !== rule.id),
            },
          })
          setRemoving(null)
          requestAnimationFrame(() => addRef.current?.focus())
        }}
      />
    </>
  )
}
