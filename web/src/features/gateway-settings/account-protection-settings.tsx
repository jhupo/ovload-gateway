import { useTranslation } from 'react-i18next'
import { ConfigurationSection } from '@/components/configuration-section'
import { type GatewayDraft } from './draft'
import { GatewayToggle } from './fields'

export function AccountProtectionSettings({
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
    <ConfigurationSection title={t('realGatewaySettings.accountProtection')}>
      <GatewayToggle
        name='accountAutoFreezeEnabled'
        namespace='realGatewaySettings'
        value={draft?.accountAutoFreezeEnabled ?? false}
        disabled={disabled}
        onChange={(value) => update('accountAutoFreezeEnabled', value)}
      />
    </ConfigurationSection>
  )
}
