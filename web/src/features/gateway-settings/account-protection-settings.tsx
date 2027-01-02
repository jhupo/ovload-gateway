import { useTranslation } from 'react-i18next'
import { ConfigurationSection } from '@/components/configuration-section'
import { numericFields, type GatewayDraft } from './draft'
import { GatewayField, GatewayToggle } from './fields'

export function AccountProtectionSettings({
  tenantError,
  draft,
  update,
  disabled,
}: {
  draft: GatewayDraft | null
  tenantError?: string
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
      <GatewayField
        name='softMaxTenantsPerAccount'
        namespace='realGatewaySettings'
        type='number'
        min={numericFields.softMaxTenantsPerAccount.min}
        max={numericFields.softMaxTenantsPerAccount.max}
        value={draft?.softMaxTenantsPerAccount ?? ''}
        error={tenantError}
        disabled={disabled}
        onChange={(value) => update('softMaxTenantsPerAccount', value)}
      />
    </ConfigurationSection>
  )
}
