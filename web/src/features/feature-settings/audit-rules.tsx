import { useId } from 'react'
import { useTranslation } from 'react-i18next'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { ConfigurationSection } from '@/components/configuration-section'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { builtinAuditRules, type AuditDraft, type AuditErrors } from './audit-draft'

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
  const stageRules = (stage: 'prompt' | 'content') =>
    value[stage].rules.length ? value[stage].rules : builtinAuditRules[stage]
  const rows = (['prompt', 'content'] as const).flatMap((stage) =>
    stageRules(stage).map((rule) => ({ stage, rule }))
  )
  const error = Object.entries(errors).find(
    ([path]) => path.startsWith('prompt.rules') || path.startsWith('content.rules')
  )?.[1]
  return (
    <ConfigurationSection title={tr('judgmentRules')}>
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
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map(({ stage, rule }) => {
              const displayName = t('auditSettings.builtinRules.' + rule.id, {
                defaultValue: rule.name,
              })
              return (
                <TableRow key={stage + rule.id}>
                  <TableCell className='max-w-56 truncate' title={displayName}>
                    {displayName}
                  </TableCell>
                  <TableCell className='whitespace-nowrap'>
                    {tr(stage === 'prompt' ? 'input' : 'output')}
                  </TableCell>
                  <TableCell className='tabular-nums'>{rule.flagThreshold}%</TableCell>
                  <TableCell className='tabular-nums'>{rule.hitThreshold}%</TableCell>
                  <TableCell>
                    <SwitchLabeled
                      size='sm'
                      containedMotion
                      aria-label={t('auditSettings.toggleRule', { name: displayName })}
                      checked={rule.enabled}
                      onCheckedChange={(enabled) => onChange({
                        ...value,
                        [stage]: {
                          ...value[stage],
                          rules: stageRules(stage).map((item) =>
                            item.id === rule.id ? { ...item, enabled } : item
                          ),
                        },
                      })}
                    />
                  </TableCell>
                </TableRow>
              )
            })}
            {!rows.length && (
              <TableRow>
                <TableCell colSpan={5} className='h-20 text-center text-muted-foreground'>
                  <span className='block w-fit sm:mx-auto'>{tr('noRules')}</span>
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
      {error && <span id={id} className='sr-only'>{tr(error)}</span>}
    </ConfigurationSection>
  )
}
