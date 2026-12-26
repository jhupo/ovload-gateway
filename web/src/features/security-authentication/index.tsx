import { useState, type ReactNode } from 'react'
import {
  KeyRound,
  Copy,
  LogIn,
  RefreshCw,
  Save,
  ShieldCheck,
  Trash2,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { useIdentitySession } from '@/stores/identity-session'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Separator } from '@/components/ui/separator'
import { ConfigurationSection } from '@/components/configuration-section'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { Main } from '@/components/layout/main'
import { QueryState } from '@/components/query-state'
import { SettingsDiscardDialog } from '@/components/settings-discard-dialog'
import { SettingsToggle } from '@/components/settings-toggle'
import { MobileSettingsActions } from '@/components/settings-actions'
import { RequestErrorToast } from '@/components/request-error-toast'
import { SettingsControlCard } from '@/components/settings-control-card'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import TabsVertical from '@/components/shadcn-space/tabs/tabs-06'
import { useAuthPolicy } from '../auth/use-auth-policy'
import { useAuthSettings } from '../general-settings/use-auth-settings'
import { QuickLoginConfiguration } from './quick-login-configuration'
import { securityNumericLimits, useSecuritySettings } from './use-security-settings'

type Tab = 'basic' | 'quickLogin'

function NumberField({
  id,
  label,
  min,
  max,
  suffix,
  value,
  onChange,
}: {
  id: string
  label: string
  min: number
  max: number
  value: number
  onChange: (value: number) => void
  suffix?: string
}) {
  return (
    <div className='min-w-0 space-y-2'>
      <Label htmlFor={id}>{label}</Label>
      <div className='flex items-center gap-2'>
        <Input
          id={id}
          type='number'
          inputMode='numeric'
          min={min}
          max={max}
          value={Number.isNaN(value) ? '' : value}
          onChange={(e) => onChange(e.target.valueAsNumber)}
          required
          step={1}
        />
        {suffix && (
          <span className='shrink-0 text-xs text-muted-foreground'>
            {suffix}
          </span>
        )}
      </div>
    </div>
  )
}

export function SecurityAuthentication() {
  const owner = useIdentitySession((s) => s.session?.id)
  return <SecurityWorkspace key={owner ?? 'signed-out'} />
}
function SecurityWorkspace() {
  const { t } = useTranslation()
  const tr = (key: string) => t(`securityAuthentication.${key}`)
  const [tab, setTab] = useState<Tab>('basic')
  const settings = useSecuritySettings()
  const authSettings = useAuthSettings(settings.canManage)
  const publicPolicy = useAuthPolicy()
  const dirty = settings.dirty || authSettings.dirty
  const pending = settings.pending || authSettings.pending
  const [rotate, setRotate] = useState(false)
  const [revoke, setRevoke] = useState(false)
  const values = settings.values
  const policy = authSettings.draft
  async function save() {
    if (settings.dirty && !(await settings.save())) return
    if (authSettings.dirty) await authSettings.save()
  }
  const tabContent: Record<Tab, ReactNode> | undefined = values && {
    quickLogin: (
      <QuickLoginConfiguration
        value={{ identityBindingEnabled: values.identityBindingEnabled, providers: values.providers }}
        onChange={settings.patch}
        errors={{}}
        secrets={settings.secrets}
        hasSecrets={settings.query.data?.hasSecrets}
        onSecretChange={settings.setSecret}
        enabledProviders={policy?.enabled_providers ?? []}
        availableProviders={
          publicPolicy.data?.mail_available ? publicPolicy.data.oauth_available : []
        }
        providersDisabled={
          !policy || authSettings.loading || authSettings.loadFailed || !!authSettings.issue
        }
        onProviderChange={(provider, enabled) => {
          if (!policy) return
          const providers = policy.enabled_providers.filter(
            (key) => key !== provider
          )
          if (enabled) providers.push(provider)
          authSettings.setDraft({ ...policy, enabled_providers: providers.sort() })
        }}
      />
    ),
    basic: (
      <div className='space-y-5'>
        <SettingsControlCard
          title={
            <span className='flex flex-wrap items-center gap-x-3 gap-y-1'>
              <span>{tr('adminKey')}</span>
              {settings.adminKey.data && (
                <span className='text-xs font-normal text-muted-foreground'>
                  {tr(
                    settings.adminKey.data.exists
                      ? 'keyConfigured'
                      : 'keyNotConfigured'
                  )}
                </span>
              )}
            </span>
          }
          compact
          className='py-1'
        >
          <div className='flex flex-wrap items-center gap-2'>
            {settings.adminKey.data?.exists && settings.adminKey.data.keyHint && (
              <code className='rounded-md bg-muted px-2.5 py-1 font-mono text-xs text-muted-foreground'>
                {settings.adminKey.data.keyHint}
              </code>
            )}
            {settings.adminKey.data?.exists && (
              <Button
                type='button'
                variant='outline'
                size='sm'
                disabled={settings.pending || !settings.canManage}
                onClick={() => setRevoke(true)}
              >
                <Trash2 className='size-3.5' />
                {tr('deleteKey')}
              </Button>
            )}
            <Button
              type='button'
              variant='outline'
              size='sm'
              disabled={
                settings.pending ||
                !settings.canManage ||
                !settings.adminKey.data
              }
              onClick={() => setRotate(true)}
            >
              <RefreshCw aria-hidden='true' className='size-3.5' />
              {tr(
                settings.adminKey.data?.exists ? 'regenerate' : 'generateKey'
              )}
            </Button>
          </div>
        </SettingsControlCard>
        {settings.adminKey.isError && (
          <RequestErrorToast message={settings.adminKey.error.message} />
        )}
        <ConfigurationSection title={tr('sessionSecurity')}>
          <div className='grid gap-4 @lg/security:grid-cols-2'>
            <NumberField
              id='access-token-minutes'
              value={values.accessTokenMinutes}
              onChange={(value) =>
                settings.patch({ accessTokenMinutes: value })
              }
              label={tr('accessTokenLifetime')}
              min={securityNumericLimits.accessTokenMinutes[0]}
              max={securityNumericLimits.accessTokenMinutes[1]}
              suffix={tr('minutes')}
            />
            <NumberField
              id='refresh-token-days'
              value={values.refreshTokenDays}
              onChange={(value) => settings.patch({ refreshTokenDays: value })}
              label={tr('refreshTokenLifetime')}
              min={securityNumericLimits.refreshTokenDays[0]}
              max={securityNumericLimits.refreshTokenDays[1]}
              suffix={tr('days')}
            />
            <NumberField
              id='pending-identity-hours'
              value={values.pendingIdentityHours}
              onChange={(pendingIdentityHours) => settings.patch({ pendingIdentityHours })}
              label={tr('pendingIdentityHours')}
              min={securityNumericLimits.pendingIdentityHours[0]}
              max={securityNumericLimits.pendingIdentityHours[1]}
            />
          </div>
          <Separator />
          <SettingsControlCard title={tr('stepUpVerification')} compact>
            <SwitchLabeled
              size='sm'
              containedMotion
              aria-label={tr('stepUpVerification')}
              checked={values.stepUpVerification}
              onCheckedChange={(value) =>
                settings.patch({ stepUpVerification: value })
              }
            />
          </SettingsControlCard>
        </ConfigurationSection>
        <ConfigurationSection title={tr('captchaProtection')}>
          <SettingsControlCard
            title={tr('enableHumanVerification')}
            compact
          >
            <SwitchLabeled
              size='sm'
              containedMotion
              aria-label={tr('enableHumanVerification')}
              checked={values.humanVerification}
              onCheckedChange={(value) =>
                settings.patch({ humanVerification: value })
              }
            />
          </SettingsControlCard>
          <Separator />
          <div className='grid min-w-0 gap-4 @lg/security:grid-cols-2'>
            <div className='min-w-0 space-y-2'>
              <Label htmlFor='captcha-site-key'>{tr('captchaSiteKey')}</Label>
              <Input
                id='captcha-site-key'
                autoComplete='off'
                value={values.captchaSiteKey}
                onChange={(e) =>
                  settings.patch({ captchaSiteKey: e.target.value })
                }
              />
              <p className='text-xs text-muted-foreground'>
                <a
                  href='https://dash.cloudflare.com/?to=/:account/turnstile'
                  target='_blank'
                  rel='noreferrer'
                  className='text-primary underline-offset-4 hover:underline'
                >
                  {tr('cloudflareDashboard')}
                </a>
              </p>
            </div>
            <div className='min-w-0 space-y-2'>
              <Label htmlFor='captcha-secret-key'>
                {tr('captchaSecretKey')}
              </Label>
              <Input
                id='captcha-secret-key'
                type='password'
                autoComplete='new-password'
                value={settings.secrets.captcha ?? ''}
                onChange={(e) => settings.setSecret('captcha', e.target.value)}
                placeholder={
                  settings.query.data?.hasSecrets.captcha
                    ? t('integrationSettings.secretSaved')
                    : ''
                }
              />
            </div>
          </div>
        </ConfigurationSection>
        <ConfigurationSection title={tr('abuseProtection')}>
          <SettingsToggle
            label={tr('invalidAuthProtection')}
            checked={values.invalidAuthProtection}
            onCheckedChange={(invalidAuthProtection) => settings.patch({ invalidAuthProtection })}
          />
          <SettingsToggle
            label={tr('accessBlock')}
            checked={values.accessBlock}
            onCheckedChange={(accessBlock) => settings.patch({ accessBlock })}
          />
          <div className='grid gap-4 @lg/security:grid-cols-2'>
            {([
              ['authRateLimit', 'authRateLimit', 'perMinute'],
              ['invalidAuthThreshold', 'invalidAuthThreshold', 'attempts'],
              ['invalidAuthBlockMinutes', 'invalidAuthBlock', 'minutes'],
            ] as const).map(([key, label, suffix]) => (
              <NumberField
                key={key}
                id={key}
                value={values[key]}
                onChange={(value) => settings.patch({ [key]: value })}
                label={tr(label)}
                min={securityNumericLimits[key][0]}
                max={securityNumericLimits[key][1]}
                suffix={tr(suffix)}
              />
            ))}
          </div>
        </ConfigurationSection>
      </div>
    ),
  }
  const actions = (
    <Button
      disabled={
        pending ||
        !dirty ||
        !settings.canManage ||
        (authSettings.dirty && (!!authSettings.issue || authSettings.loadFailed))
      }
      onClick={() => void save()}
    >
      <Save aria-hidden='true' className='size-4' />
      {tr('save')}
    </Button>
  )
  return (
    <>
      <ConfirmDialog
        open={revoke}
        onOpenChange={setRevoke}
        title={tr('deleteKeyTitle')}
        desc={tr('deleteKeyDescription')}
        confirmText={tr('deleteKey')}
        destructive
        isLoading={settings.pending}
        handleConfirm={async () => {
          await settings.revokeKey()
          setRevoke(false)
        }}
      />
      <ConfirmDialog
        open={rotate}
        onOpenChange={setRotate}
        title={tr(
          settings.adminKey.data?.exists ? 'regenerateTitle' : 'generateKey'
        )}
        desc={tr(
          settings.adminKey.data?.exists
            ? 'regenerateDescription'
            : 'keyDialogDescription'
        )}
        confirmText={tr(
          settings.adminKey.data?.exists ? 'regenerate' : 'generateKey'
        )}
        handleConfirm={() => {
          setRotate(false)
          void settings.regenerate()
        }}
      />
      <SettingsDiscardDialog
        dirty={dirty || pending}
        title={t('generalSettings.discard')}
        cancelText={t('common.cancel')}
        confirmText={t('common.discard')}
      />
      <Dialog
        open={!!settings.key}
        onOpenChange={(open) => {
          if (!open) settings.setKey('')
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{tr('keyDialogTitle')}</DialogTitle>
            <DialogDescription>{tr('keyDialogDescription')}</DialogDescription>
          </DialogHeader>
          <Input
            readOnly
            aria-label={tr('keyDialogTitle')}
            value={settings.key}
          />
          <Button
            onClick={async () => {
              try {
                await navigator.clipboard.writeText(settings.key)
                toast.success(tr('keyCopied'))
              } catch {
                toast.error(tr('keyCopyFailed'))
              }
            }}
          >
            <Copy />
            {tr('copyKey')}
          </Button>
        </DialogContent>
      </Dialog>
      <Main id='content' fixed>
        <div
          data-slot='page-heading'
          className='flex min-w-0 shrink-0 flex-wrap items-center justify-between gap-3'
        >
          <div className='flex min-w-0 flex-wrap items-center gap-3'>
            <h1 className='text-2xl font-semibold tracking-tight'>
              {tr('title')}
            </h1>
          </div>
          <div className='hidden shrink-0 gap-2 md:flex'>{actions}</div>
        </div>
        <TabsVertical
          value={tab}
          onValueChange={(value) => setTab(value as Tab)}
          label={tr('title')}
          items={[
            { id: 'basic', label: tr('basic'), icon: ShieldCheck },
            { id: 'quickLogin', label: tr('quickLogin'), icon: LogIn },
          ]}
        >
          <div className='@container/security min-w-0 space-y-6'>
            <div className='flex items-center gap-2'>
              {tab === 'basic' && (
                <KeyRound aria-hidden='true' className='size-4 text-primary' />
              )}
              {tab === 'quickLogin' && (
                <LogIn aria-hidden='true' className='size-4 text-primary' />
              )}
              <h2 className='text-base font-semibold'>{tr(tab)}</h2>
            </div>
            <Separator />
            {tab === 'quickLogin' && (authSettings.issue || authSettings.loadFailed) && (
              <RequestErrorToast
                message={
                  authSettings.issue
                    ? t(`generalSettings.${authSettings.issue}`)
                    : t('featureAvailability.unavailable')
                }
                retry={authSettings.load}
                busy={authSettings.loading}
              />
            )}
            <fieldset
              disabled={pending || !settings.canManage}
              className='min-w-0'
            >
              {tabContent ? tabContent[tab] : settings.canManage ? (
                <QueryState variant='form' error={settings.query.error} retry={settings.query.refetch} busy={settings.query.isFetching} />
              ) : (
                <RequestErrorToast persistent message={t('identity.permissionRequired')} />
              )}
            </fieldset>
          </div>
        </TabsVertical>
      </Main>
      <MobileSettingsActions>{actions}</MobileSettingsActions>
    </>
  )
}
