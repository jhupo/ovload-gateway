import { useTranslation } from 'react-i18next'
import { SettingsControlCard } from '@/components/settings-control-card'
import { type GatewayDraft } from './draft'
import { GatewaySelect } from './fields'

export function SchedulingSettings({
  draft,
  update,
  disabled,
}: {
  draft: GatewayDraft | null
  update: <K extends keyof GatewayDraft>(key: K, value: GatewayDraft[K]) => void
  disabled: boolean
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
    </SettingsControlCard>
  )
}
