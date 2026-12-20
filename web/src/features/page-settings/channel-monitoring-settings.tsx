import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import {
  accountProviderLabel,
  aggregatePlatformCounts,
} from '@/lib/upstream-platforms'
import { useSettingsGroups } from '@/hooks/use-settings-options'
import { errorCategories } from '@/api/contracts/channel-errors'
import { SettingsSelectionTable } from '@/components/settings-selection-table'
import { type ChannelMonitoringDraft } from './channel-monitoring-draft'

export function ChannelMonitoringSettings({
  value,
  onChange,
}: {
  value: ChannelMonitoringDraft
  onChange: (value: ChannelMonitoringDraft) => void
}) {
  const { t } = useTranslation()
  const groups = useSettingsGroups()
  const groupOptions = useMemo(
    () =>
      groups.map((group) => ({
        id: group.id,
        name: group.name,
        detail: Object.keys(aggregatePlatformCounts(group.providerCounts))
          .map((provider) => accountProviderLabel(provider))
          .join(', '),
        status: t('groups.' + (group.enabled ? 'active' : 'disabled')),
        visibility: t('groups.' + group.visibility),
        accountCount: group.memberCount,
      })),
    [t, groups]
  )
  const errorOptions = useMemo(
    () =>
      errorCategories.map((error) => ({
        id: error,
        name: t('channelConfig.errorCategories.' + error),
        detail: error,
      })),
    [t]
  )
  return (
    <div className='min-w-0 space-y-6'>
      <SettingsSelectionTable
        title={t('channelConfig.monitorGroups')}
        addLabel={t('channelMonitoringSettings.addGroup')}
        selectLabel={t('channelMonitoringSettings.selectGroup')}
        detailLabel={t('groups.platform')}
        options={groupOptions}
        selected={value.groupIds}
        onChange={(groupIds) => onChange({ ...value, groupIds })}
        testId='channel-monitoring-groups'
        filterDetail
      />
      <SettingsSelectionTable
        title={t('channelMonitoringSettings.errors')}
        addLabel={t('channelMonitoringSettings.addError')}
        selectLabel={t('channelMonitoringSettings.selectError')}
        detailLabel={t('channelMonitoringSettings.errorCode')}
        options={errorOptions}
        selected={value.ignoredErrors}
        onChange={(ignoredErrors) =>
          onChange({
            ...value,
            ignoredErrors:
              ignoredErrors as ChannelMonitoringDraft['ignoredErrors'],
          })
        }
        testId='channel-monitoring-errors'
      />
    </div>
  )
}
