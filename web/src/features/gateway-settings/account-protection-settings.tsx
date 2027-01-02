import { useTranslation } from 'react-i18next'
import { degradedActions, type DegradedAccountAction, type QualityProbeSettings } from '@/api/contracts/settings'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { ConfigurationSection } from '@/components/configuration-section'
import { numericFields, type GatewayDraft } from './draft'
import { GatewayField, GatewaySelect, GatewayToggle } from './fields'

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
  const policy = draft?.qualityProbe
  const change = (values: Partial<QualityProbeSettings>) => {
    if (policy) update('qualityProbe', { ...policy, ...values })
  }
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
      {policy && (
        <>
          <div className='flex flex-wrap items-center gap-3'>
            <GatewayToggle name='qualityProbe' namespace='realGatewaySettings'
              value={policy.enabled} disabled={disabled} onChange={(enabled) => change({ enabled })} />
            <Select disabled={disabled} value={String(policy.intervalHours)}
              onValueChange={(value) => change({ intervalHours: Number(value) })}>
              <SelectTrigger size='sm' aria-label={t('realGatewaySettings.intervalHours')}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {Array.from(new Set([6, 12, 24, policy.intervalHours])).sort((a, b) => a - b).map((hours) => (
                  <SelectItem key={hours} value={String(hours)}>
                    {t('realGatewaySettings.hours', { hours })}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Label htmlFor='degraded-action'>{t('realGatewaySettings.degradedAction')}</Label>
            <GatewaySelect id='degraded-action' name='degradedAction' namespace='realGatewaySettings'
              value={policy.degradedAction} options={degradedActions} disabled={disabled}
              onChange={(value) => change({ degradedAction: value as DegradedAccountAction })} />
          </div>
          <div className='grid min-w-0 gap-3 @xl/gateway:grid-cols-2 @3xl/gateway:grid-cols-4'>
            {['openai', 'claude', 'gemini', 'xai'].map((provider) => (
              <GatewayField key={provider} name={provider} namespace='realGatewaySettings.probeModels'
                value={policy.providerModels[provider] ?? ''} disabled={disabled}
                onChange={(value) => {
                  const providerModels = { ...policy.providerModels }
                  if (value) providerModels[provider] = value
                  else delete providerModels[provider]
                  change({ providerModels })
                }} />
            ))}
          </div>
        </>
      )}
    </ConfigurationSection>
  )
}
