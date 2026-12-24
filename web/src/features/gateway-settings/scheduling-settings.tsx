import { useTranslation } from 'react-i18next'
import { SettingsControlCard } from '@/components/settings-control-card'
import { type GatewayDraft } from './draft'
import { GatewayField, GatewaySelect } from './fields'

export function SchedulingSettings({
  draft,
  update,
  disabled,
  retryableStatusesError,
}: {
  draft: GatewayDraft | null
  update: <K extends keyof GatewayDraft>(key: K, value: GatewayDraft[K]) => void
  disabled: boolean
  retryableStatusesError?: string
}) {
  const { t } = useTranslation()
  return (
    <SettingsControlCard
      title={t('realGatewaySettings.rotationStrategy')}
      compact
      wrapControls
    >
      <GatewaySelect
        name='rotationStrategy'
        id='scheduling-rotation'
        namespace='realGatewaySettings'
        value={draft?.rotationStrategy ?? ''}
        options={['smart', 'quota_reset_priority', 'round_robin', 'sticky']}
        disabled={disabled}
        onChange={(value) =>
          update('rotationStrategy', value as GatewayDraft['rotationStrategy'])
        }
      />
      <GatewayField
        name='retryableHttpStatuses'
        namespace='realGatewaySettings'
        value={draft?.retryableHttpStatuses ?? ''}
        error={retryableStatusesError}
        disabled={disabled}
        onChange={(value) => update('retryableHttpStatuses', value)}
      />
    </SettingsControlCard>
  )
}
