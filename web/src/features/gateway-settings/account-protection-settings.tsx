import { useTranslation } from 'react-i18next'
import { ConfigurationSection } from '@/components/configuration-section'
import { numericFields, type GatewayDraft, type GatewayErrors } from './draft'
import { GatewayField, GatewayToggle } from './fields'

export function AccountProtectionSettings({
  draft,
  errors,
  update,
  disabled,
}: {
  draft: GatewayDraft | null
  errors: GatewayErrors
  update: <K extends keyof GatewayDraft>(key: K, value: GatewayDraft[K]) => void
  disabled: boolean
}) {
  const { t } = useTranslation()
  const grid =
    'grid min-w-0 grid-cols-1 gap-4 @xl/gateway:grid-cols-2 @3xl/gateway:grid-cols-3'
  const field = (
    name:
      | 'accountAutoFreezeThreshold'
      | 'accountAutoFreezeWindowSeconds'
      | 'accountAutoFreezeDurationSeconds'
      | 'accountAutoFreezeProbeModel'
  ) => {
    const bounds =
      name === 'accountAutoFreezeProbeModel' ? undefined : numericFields[name]
    return (
      <GatewayField
        name={name}
        namespace='realGatewaySettings'
        value={draft?.[name] ?? ''}
        disabled={disabled}
        error={errors[name]}
        type={bounds ? 'number' : 'text'}
        min={bounds?.min}
        max={bounds?.max}
        onChange={(value) => update(name, value)}
      />
    )
  }
  return (
    <ConfigurationSection
      title={t('realGatewaySettings.accountProtection')}
      action={
        <GatewayToggle
          name='accountAutoFreezeEnabled'
          namespace='realGatewaySettings'
          value={draft?.accountAutoFreezeEnabled ?? false}
          disabled={disabled}
          onChange={(value) => update('accountAutoFreezeEnabled', value)}
        />
      }
    >
      <div className={grid}>
        {field('accountAutoFreezeThreshold')}
        {field('accountAutoFreezeWindowSeconds')}
        {field('accountAutoFreezeDurationSeconds')}
      </div>
      <div className='grid min-w-0 grid-cols-1 gap-4 @xl/gateway:grid-cols-2'>
        {(
          [
            'accountAutoFreezeProbeEnabled',
            'accountAutoFreezeAdaptiveConcurrency',
          ] as const
        ).map((name) => (
          <GatewayToggle
            key={name}
            name={name}
            namespace='realGatewaySettings'
            value={draft?.[name] ?? false}
            disabled={disabled}
            onChange={(value) => update(name, value)}
          />
        ))}
      </div>
      {field('accountAutoFreezeProbeModel')}
    </ConfigurationSection>
  )
}
