import { Copy } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  loginProviders,
  oauthCallbackUrl,
  type LoginProvider,
  type QuickLoginConfig,
} from '@/lib/login-providers'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Separator } from '@/components/ui/separator'
import { ConfigurationSection } from '@/components/configuration-section'
import { SettingsControlCard } from '@/components/settings-control-card'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'

export function QuickLoginConfiguration({
  value,
  onChange,
  errors,
  secrets = {},
  hasSecrets = {},
  onSecretChange,
  enabledProviders,
  availableProviders,
  providersDisabled,
  onProviderChange,
}: {
  value: QuickLoginConfig
  onChange: (value: QuickLoginConfig) => void
  errors: Record<string, string>
  secrets?: Record<string, string>
  hasSecrets?: Record<string, boolean>
  onSecretChange?: (name: string, value: string) => void
  enabledProviders: string[]
  availableProviders: string[]
  providersDisabled: boolean
  onProviderChange: (provider: LoginProvider, enabled: boolean) => void
}) {
  const { t } = useTranslation()
  return (
    <ConfigurationSection title={t('generalSettings.quickLogin')}>
      <SettingsControlCard title={t('generalSettings.identityBinding')} compact>
        <SwitchLabeled
          size='sm'
          containedMotion
          aria-label={t('generalSettings.identityBinding')}
          checked={value.identityBindingEnabled}
          onCheckedChange={(identityBindingEnabled) =>
            onChange({ ...value, identityBindingEnabled })
          }
        />
      </SettingsControlCard>
      <Separator />
      <div className='grid gap-3'>
        {loginProviders.map((key) => {
          const name = t(`securityAuthentication.providers.${key}`)
          const provider = value.providers[key]
          const callbackUrl = oauthCallbackUrl(key, provider.callbackUrl)
          const enabled = enabledProviders.includes(key)
          const patch = (next: Partial<typeof provider>) =>
            onChange({
              ...value,
              providers: {
                ...value.providers,
                [key]: { ...provider, ...next },
              },
            })
          return (
            <ConfigurationSection
              key={key}
              title={name}
              action={
                <SwitchLabeled
                  size='sm'
                  containedMotion
                  aria-label={name + ' ' + t('generalSettings.quickLogin')}
                  checked={enabled}
                  disabled={
                    providersDisabled || (!enabled && !availableProviders.includes(key))
                  }
                  onCheckedChange={(checked) => onProviderChange(key, checked)}
                />
              }
              contentClassName='@container/provider'
            >
              <div className='grid gap-4 @lg/provider:grid-cols-2'>
                <div className='min-w-0 space-y-2'>
                  <Label htmlFor={key + '-client-id'}>{t('securityAuthentication.clientId')}</Label>
                  <Input
                    id={key + '-client-id'}
                    name={key + '-client-id'}
                    value={provider.clientId}
                    autoComplete='off'
                    spellCheck={false}
                    maxLength={200}
                    aria-invalid={!!errors[key + 'ClientId']}
                    aria-describedby={
                      errors[key + 'ClientId']
                        ? key + '-client-error'
                        : undefined
                    }
                    onChange={(event) =>
                      patch({ clientId: event.target.value })
                    }
                  />
                  {errors[key + 'ClientId'] && (
                    <p id={key + '-client-error'} className='sr-only'>
                      {errors[key + 'ClientId']}
                    </p>
                  )}
                </div>
                <div className='min-w-0 space-y-2'>
                  <Label htmlFor={key + '-secret'}>{t('securityAuthentication.clientSecret')}</Label>
                  <Input
                    id={key + '-secret'}
                    type='password'
                    autoComplete='new-password'
                    value={secrets[key] ?? ''}
                    onChange={(e) => onSecretChange?.(key, e.target.value)}
                    placeholder={
                      hasSecrets[key] ? t('integrationSettings.secretSaved') : undefined
                    }
                  />
                </div>
              </div>
              <div className='flex items-center gap-2'>
                <Input
                  id={key + '-callback'}
                  aria-label={`${name} ${t('generalSettings.callbackUrl')}`}
                  value={callbackUrl}
                  readOnly
                />
                <Button
                  type='button'
                  variant='outline'
                  size='icon'
                  aria-label={`${t('common.copy')} ${name} ${t('generalSettings.callbackUrl')}`}
                  title={t('common.copy')}
                  onClick={async () => {
                    try {
                      await navigator.clipboard.writeText(callbackUrl)
                      toast.success(t('helpCenter.copied'))
                    } catch {
                      toast.error(t('helpCenter.copyFailed'))
                    }
                  }}
                >
                  <Copy aria-hidden='true' />
                </Button>
              </div>
            </ConfigurationSection>
          )
        })}
      </div>
    </ConfigurationSection>
  )
}
