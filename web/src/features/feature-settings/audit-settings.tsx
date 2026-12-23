import { type RefObject } from 'react'
import { useTranslation } from 'react-i18next'
import {
  accountProviderLabel,
  aggregatePlatformCounts,
} from '@/lib/upstream-platforms'
import { useSettingsGroups } from '@/hooks/use-settings-options'
import { ConfigurationSection } from '@/components/configuration-section'
import { SettingsControlCard } from '@/components/settings-control-card'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { type AuditDraft, type AuditErrors } from './audit-draft'
import { SettingsSelectionTable } from '@/components/settings-selection-table'
import { EndpointPool } from './audit-endpoint-pool'
import { AuditRules } from './audit-rules'
import { Choice, Field } from './audit-fields'
import { AuditOptionsDialog, type AuditCredentials } from './audit-options-dialog'

function AuditGroups({
  value,
  onChange,
  errors,
}: {
  value: string[]
  onChange: (groupIds: string[]) => void
  errors: AuditErrors
}) {
  const { t, i18n } = useTranslation()
  const groups = useSettingsGroups()
  const number = new Intl.NumberFormat(i18n.resolvedLanguage, {
    maximumFractionDigits: 4,
  })
  return (
    <SettingsSelectionTable
      title={t('auditSettings.scope')}
      addLabel={t('auditSettings.addGroup')}
      selectLabel={t('auditSettings.selectGroup')}
      detailLabel={t('groups.platform')}
      rateLabel={t('groups.rate')}
      options={groups.map((group) => ({
        id: group.id,
        name: group.name,
        detail: Object.keys(aggregatePlatformCounts(group.providerCounts))
          .map((provider) => accountProviderLabel(provider))
          .join(', '),
        status: t('groups.' + (group.enabled ? 'active' : 'disabled')),
        visibility: t('groups.' + group.visibility),
        accountCount: group.memberCount,
        rate: number.format(group.retailMultiplierBps / 10000) + '×',
      }))}
      selected={value}
      onChange={onChange}
      testId='audit-scope'
      filterDetail
      fieldName='shared.groupIds'
      error={
        errors['shared.groupIds']
          ? t('auditSettings.' + errors['shared.groupIds'])
          : undefined
      }
    />
  )
}

export function AuditSettings({
  value,
  onChange,
  errors,
  formRef,
  onSave,
  credentials,
}: {
  value: AuditDraft
  onChange: (value: AuditDraft) => void
  errors: AuditErrors
  formRef: RefObject<HTMLFormElement | null>
  onSave: () => void
  credentials: AuditCredentials
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t('auditSettings.' + key)
  return (
    <form
      ref={formRef}
      noValidate
      className='@container/audit w-full space-y-6'
      onSubmit={(event) => {
        event.preventDefault()
        onSave()
      }}
    >
      <ConfigurationSection
        title={tr('controls')}
        action={
          <div className='grid w-full grid-cols-1 gap-2 sm:flex sm:w-auto sm:flex-wrap sm:gap-1.5'>
            {(['policy', 'retention'] as const).map((kind) => (
              <AuditOptionsDialog
                key={kind}
                errors={errors}
                kind={kind}
                value={value}
                onChange={onChange}
              />
            ))}
          </div>
        }
      >
        <div className='grid grid-cols-1 gap-3 @lg/audit:grid-cols-2'>
          {(['prompt', 'content'] as const).map((stage) => (
            <SettingsControlCard
              key={stage}
              compact
              title={tr(stage === 'prompt' ? 'input' : 'output')}
            >
              <SwitchLabeled
                size='sm'
                containedMotion
                aria-label={tr(
                  stage === 'prompt' ? 'promptEnabled' : 'contentEnabled'
                )}
                checked={value[stage].enabled}
                onCheckedChange={(enabled) =>
                  onChange({ ...value, [stage]: { ...value[stage], enabled } })
                }
              />
            </SettingsControlCard>
          ))}
        </div>
      </ConfigurationSection>
      <ConfigurationSection title={tr('detection')}>
        <Choice
          path='shared.keywordMode'
          label={tr('keywordMode')}
          value={value.shared.keywordMode}
          errors={errors}
          options={['keyword_only', 'keyword_and_api', 'api_only'].map((mode) => ({
            value: mode,
            label: tr('keywordModes.' + mode),
          }))}
          onChange={(keywordMode) => onChange({
            ...value,
            shared: { ...value.shared, keywordMode: keywordMode as AuditDraft['shared']['keywordMode'] },
          })}
        />
        <Field
          path='shared.keywords'
          label={tr('keywordList')}
          value={value.shared.keywords}
          multiline
          errors={errors}
          onChange={(keywords) => onChange({ ...value, shared: { ...value.shared, keywords } })}
        />
      </ConfigurationSection>
      <AuditRules value={value} onChange={onChange} errors={errors} />
      <EndpointPool
        credentials={credentials}
        value={value.shared.endpoints}
        errors={errors}
        onChange={(endpoints) =>
          onChange({ ...value, shared: { ...value.shared, endpoints } })
        }
      />
      <AuditGroups
        value={value.shared.groupIds}
        errors={errors}
        onChange={(groupIds) =>
          onChange({ ...value, shared: { ...value.shared, groupIds } })
        }
      />
    </form>
  )
}
