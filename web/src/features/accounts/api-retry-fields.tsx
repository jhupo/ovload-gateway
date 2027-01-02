import { useTranslation } from 'react-i18next'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { SettingsToggle } from '@/components/settings-toggle'
import type { ApiRetryPolicyDraft } from './settings'

export function AccountApiRetryFields({
  value,
  disabled,
  invalid,
  validationId,
  onChange,
}: {
  value: ApiRetryPolicyDraft
  disabled: boolean
  invalid: string | null
  validationId: string
  onChange: (value: ApiRetryPolicyDraft) => void
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`upstreamAccounts.${key}`)

  return (
    <fieldset
      disabled={disabled}
      className='min-w-0 space-y-4 rounded-lg border p-4'
    >
      <SettingsToggle
        label={tr('poolMode')}
        checked={value.poolMode}
        disabled={disabled}
        onCheckedChange={(poolMode) => onChange({ ...value, poolMode })}
      />
      {value.poolMode && (
        <div className='grid grid-cols-1 gap-4 sm:grid-cols-2'>
          <div className='space-y-2'>
            <Label htmlFor='account-sameAccountMaxRetries'>
              {tr('sameAccountMaxRetries')}
            </Label>
            <Input
              id='account-sameAccountMaxRetries'
              type='number'
              min={0}
              max={10}
              step={1}
              inputMode='numeric'
              value={value.sameAccountMaxRetries}
              aria-invalid={invalid === 'sameAccountMaxRetries'}
              aria-describedby={
                invalid === 'sameAccountMaxRetries' ? validationId : undefined
              }
              onChange={(event) =>
                onChange({ ...value, sameAccountMaxRetries: event.target.value })
              }
            />
          </div>
          <div className='space-y-2'>
            <Label htmlFor='account-sameAccountRetryStatuses'>
              {tr('sameAccountRetryStatuses')}
            </Label>
            <Input
              id='account-sameAccountRetryStatuses'
              autoComplete='off'
              spellCheck={false}
              placeholder='401, 403, 429'
              value={value.sameAccountRetryStatuses}
              aria-invalid={invalid === 'sameAccountRetryStatuses'}
              aria-describedby={
                invalid === 'sameAccountRetryStatuses'
                  ? validationId
                  : undefined
              }
              onChange={(event) =>
                onChange({
                  ...value,
                  sameAccountRetryStatuses: event.target.value,
                })
              }
            />
          </div>
        </div>
      )}
      <SettingsToggle
        label={tr('customErrorCodes')}
        checked={value.customErrorCodesEnabled}
        disabled={disabled}
        onCheckedChange={(customErrorCodesEnabled) =>
          onChange({ ...value, customErrorCodesEnabled })
        }
      />
      {value.customErrorCodesEnabled && (
        <div className='space-y-2'>
          <Label htmlFor='account-customErrorCodes'>
            {tr('customErrorCodesList')}
          </Label>
          <Input
            id='account-customErrorCodes'
            autoComplete='off'
            spellCheck={false}
            placeholder='401, 403, 429, 503'
            value={value.customErrorCodes}
            aria-invalid={invalid === 'customErrorCodes'}
            aria-describedby={
              invalid === 'customErrorCodes' ? validationId : undefined
            }
            onChange={(event) =>
              onChange({ ...value, customErrorCodes: event.target.value })
            }
          />
        </div>
      )}
    </fieldset>
  )
}
