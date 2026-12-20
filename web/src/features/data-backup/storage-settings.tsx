import { useState, type FormEvent, type Ref } from 'react'
import { Server } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { backups, type BackupSettings, type BackupStorage } from '@/api/backups'
import { integrations } from '@/api/integrations'
import { useIdentitySession } from '@/stores/identity-session'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ConfigurationSection } from '@/components/configuration-section'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { BackupField, deriveS3Defaults } from './fields'

export function StorageSettings({
  formRef,
  settings,
  owner,
  disabled,
  draft,
  onDraftChange,
  onSaved,
  onBusyChange,
}: {
  formRef: Ref<HTMLFormElement>
  settings: BackupSettings
  owner: string
  disabled: boolean
  onSaved: (settings: BackupSettings) => void
  onBusyChange: (pending: boolean) => void
  draft: BackupStorage | null
  onDraftChange: (draft: BackupStorage | null) => void
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`liveInfrastructure.${key}`)
  const [pending, setPending] = useState(false)
  const values = draft ?? {
    endpoint: settings.endpoint ?? '',
    region: settings.region ?? '',
    bucket: settings.bucket ?? '',
    prefix: settings.prefix || 'ovload',
    accessKeyId: '',
    secretAccessKey: '',
    forcePathStyle: settings.forcePathStyle,
  }
  function change<K extends keyof BackupStorage>(
    key: K,
    value: BackupStorage[K]
  ) {
    onDraftChange({ ...values, [key]: value })
  }
  function busy(value: boolean) {
    setPending(value)
    onBusyChange(value)
  }
  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (
      !draft ||
      pending ||
      disabled ||
      useIdentitySession.getState().session?.id !== owner ||
      !event.currentTarget.reportValidity()
    )
      return
    let endpoint: URL
    try {
      endpoint = new URL(values.endpoint)
    } catch {
      toast.error(tr('invalid'), { id: 'backup-storage' })
      return
    }
    if (
      endpoint.protocol !== 'https:' ||
      endpoint.username ||
      endpoint.password ||
      endpoint.search ||
      endpoint.hash
    ) {
      toast.error(tr('invalid'), { id: 'backup-storage' })
      return
    }
    busy(true)
    try {
      const result = await backups.storage({
        ...values,
        ...deriveS3Defaults(values.endpoint, settings),
        secretAccessKey: values.secretAccessKey || undefined,
      })
      if (useIdentitySession.getState().session?.id !== owner) return
      onDraftChange(null)
      onSaved(result)
      toast.success(tr('saved'))
    } catch (error) {
      if (useIdentitySession.getState().session?.id === owner)
        toast.error(
          error instanceof Error ? error.message : tr('unavailable'),
          { id: 'backup-storage' }
        )
    } finally {
      busy(false)
    }
  }
  async function toggle(enabled: boolean) {
    if (
      pending ||
      disabled ||
      draft ||
      useIdentitySession.getState().session?.id !== owner
    )
      return
    busy(true)
    try {
      await integrations.backupToggle(settings.storageRevision, enabled)
      const result = await backups.settings()
      if (useIdentitySession.getState().session?.id === owner) {
        onSaved(result)
        toast.success(tr('saved'))
      }
    } catch (error) {
      if (useIdentitySession.getState().session?.id === owner)
        toast.error(error instanceof Error ? error.message : tr('unavailable'))
    } finally {
      busy(false)
    }
  }
  async function test() {
    if (
      pending ||
      disabled ||
      draft ||
      useIdentitySession.getState().session?.id !== owner
    )
      return
    busy(true)
    try {
      const result = await backups.test()
      if (useIdentitySession.getState().session?.id !== owner) return
      if (result.ok) {
        const refreshed = await backups.settings()
        if (useIdentitySession.getState().session?.id !== owner) return
        onSaved(refreshed)
        if (!refreshed.storageEnabled) {
          await integrations.backupToggle(refreshed.storageRevision, true)
          if (useIdentitySession.getState().session?.id !== owner) return
          const enabled = await backups.settings()
          if (useIdentitySession.getState().session?.id !== owner) return
          onSaved(enabled)
        }
        toast.success(tr('testPassed'))
      } else toast.error(tr('testFailed'), { id: 'backup-storage-test' })
    } catch (error) {
      if (useIdentitySession.getState().session?.id === owner)
        toast.error(
          error instanceof Error ? error.message : tr('unavailable'),
          { id: 'backup-storage-test' }
        )
    } finally {
      busy(false)
    }
  }
  return (
    <ConfigurationSection
      title={t('dataBackup.storageTitle')}
      action={
        <div className='flex items-center gap-3'>
          <Badge variant='outline' aria-label={t('dataBackup.storageStatus')}>
            {tr(settings.verified ? 'verified' : 'unverified')}
          </Badge>
          <SwitchLabeled
            size='sm'
            containedMotion
            checked={settings.storageEnabled}
            disabled={
              disabled ||
              pending ||
              !!draft ||
              (!settings.storageEnabled && !settings.verified)
            }
            onCheckedChange={(enabled) => void toggle(enabled)}
            aria-label={t('dataBackup.enableStorage')}
          />
        </div>
      }
    >
      <form ref={formRef} onSubmit={save} className='space-y-4'>
        <fieldset
          disabled={disabled || pending}
          className='grid min-w-0 gap-4 @lg/backup:grid-cols-2'
        >
          {(['endpoint', 'bucket', 'prefix'] as const).map(
            (key) => (
              <BackupField
                key={key}
                id={`backup-${key}`}
                label={t(
                  `dataBackup.${key === 'prefix' ? 'keyPrefix' : key}`
                )}
                value={values[key]}
                required
                maxLength={key === 'endpoint' ? 2048 : 255}
                onChange={(event) => change(key, event.target.value)}
              />
            )
          )}
          <BackupField
            id='backup-access-key'
            label={t('dataBackup.accessKey')}
            type='password'
            required
            maxLength={255}
            value={values.accessKeyId}
            placeholder={
              settings.hasAccessKey ? tr('savedCredentialReenter') : ''
            }
            onChange={(event) => change('accessKeyId', event.target.value)}
          />
          <BackupField
            id='backup-secret-key'
            label={t('dataBackup.secretKey')}
            type='password'
            required={!settings.hasSecret}
            maxLength={512}
            value={values.secretAccessKey ?? ''}
            placeholder={settings.hasSecret ? tr('savedCredentialKeep') : ''}
            onChange={(event) =>
              change('secretAccessKey', event.target.value)
            }
          />
        </fieldset>
        <div className='flex justify-end gap-2 border-t pt-4'>
          <Button
            type='button'
            variant='outline'
            size='sm'
            disabled={
              disabled ||
              pending ||
              !!draft ||
              !settings.hasSecret ||
              !settings.endpoint
            }
            onClick={() => void test()}
          >
            <Server />
            {t('dataBackup.testConnection')}
          </Button>
        </div>
      </form>
    </ConfigurationSection>
  )
}
