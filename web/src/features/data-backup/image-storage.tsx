import { useState, type FormEvent } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Save, Server } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { backups, type ImageStorage } from '@/api/backups'
import { useIdentitySession } from '@/stores/identity-session'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ConfigurationSection } from '@/components/configuration-section'
import { QueryState } from '@/components/query-state'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { BackupField, deriveS3Defaults } from './fields'

export function ImageStorageSettings({
  owner,
  disabled,
  draft,
  onDraftChange,
  onBusyChange,
}: {
  owner: string
  disabled: boolean
  draft: ImageStorage | null
  onDraftChange: (draft: ImageStorage | null) => void
  onBusyChange: (value: boolean) => void
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`liveInfrastructure.${key}`)
  const client = useQueryClient()
  const [pending, setPending] = useState(false)
  const query = useQuery({
    queryKey: ['image-storage', owner],
    queryFn: ({ signal }) => backups.imageSettings(signal),
    retry: false,
    gcTime: 0,
  })
  const settings = query.data
  const values =
    draft ??
    (settings ? { ...settings, accessKeyId: '', secretAccessKey: '' } : null)
  const owns = () => useIdentitySession.getState().session?.id === owner
  function change<K extends keyof ImageStorage>(
    key: K,
    value: ImageStorage[K]
  ) {
    if (values) onDraftChange({ ...values, [key]: value })
  }
  function busy(value: boolean) {
    setPending(value)
    onBusyChange(value)
  }
  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (
      !values ||
      pending ||
      disabled ||
      !owns() ||
      !event.currentTarget.reportValidity()
    )
      return
    busy(true)
    try {
      const result = await backups.imageStorage({
        enabled: values.enabled,
        endpoint: values.endpoint,
        ...deriveS3Defaults(values.endpoint, settings),
        bucket: values.bucket,
        prefix: values.prefix,
        publicDomain: values.publicDomain,
        presignedExpiryHours: settings?.presignedExpiryHours || 24,
        accessKeyId: values.accessKeyId || undefined,
        secretAccessKey: values.secretAccessKey || undefined,
      })
      if (!owns()) return
      client.setQueryData(['image-storage', owner], result)
      onDraftChange(null)
      toast.success(tr('saved'))
    } catch (error) {
      if (owns())
        toast.error(error instanceof Error ? error.message : tr('unavailable'))
    } finally {
      busy(false)
    }
  }
  async function test() {
    if (pending || disabled || draft || !owns()) return
    busy(true)
    try {
      const result = await backups.testImages()
      if (!owns()) return
      await query.refetch()
      if (result.ok) toast.success(tr('testPassed'))
      else toast.error(result.message || tr('testFailed'))
    } catch (error) {
      if (owns())
        toast.error(error instanceof Error ? error.message : tr('unavailable'))
    } finally {
      busy(false)
    }
  }
  return (
    <ConfigurationSection
      title={t('dataBackup.asyncStorageTitle')}
      action={
        settings &&
        values && (
          <div className='flex items-center gap-3'>
            <Badge variant='outline'>
              {tr(settings.verified ? 'verified' : 'unverified')}
            </Badge>
            <SwitchLabeled
              size='sm'
              containedMotion
              checked={values.enabled}
              disabled={disabled || pending}
              aria-label={t('dataBackup.enableAsyncStorage')}
              onCheckedChange={(value) => change('enabled', value)}
            />
          </div>
        )
      }
    >
      {!settings && (
        <QueryState
          error={query.error}
          retry={query.refetch}
          busy={query.isFetching}
        />
      )}
      {settings && values && (
        <form onSubmit={save} className='space-y-4'>
          <fieldset
            disabled={disabled || pending}
            className='grid min-w-0 gap-4 @lg/backup:grid-cols-2'
          >
            {(['endpoint', 'bucket', 'prefix'] as const).map(
              (key) => (
                <BackupField
                  key={key}
                  id={`image-${key}`}
                  label={t(
                    `dataBackup.${key === 'prefix' ? 'keyPrefix' : key}`
                  )}
                  value={values[key]}
                  required={values.enabled && key !== 'prefix'}
                  maxLength={key === 'endpoint' ? 2048 : 255}
                  onChange={(event) => change(key, event.target.value)}
                />
              )
            )}
            <BackupField
              id='image-access-key'
              label={t('dataBackup.accessKey')}
              type='password'
              required={values.enabled && !settings.hasAccessKey}
              maxLength={512}
              value={values.accessKeyId}
              placeholder={
                settings.hasAccessKey ? tr('savedCredentialKeep') : ''
              }
              onChange={(event) => change('accessKeyId', event.target.value)}
            />
            <BackupField
              id='image-secret-key'
              label={t('dataBackup.secretKey')}
              type='password'
              required={values.enabled && !settings.hasSecret}
              maxLength={512}
              value={values.secretAccessKey ?? ''}
              placeholder={
                settings.hasSecret ? tr('savedCredentialKeep') : ''
              }
              onChange={(event) =>
                change('secretAccessKey', event.target.value)
              }
            />
            <BackupField
              id='image-public-domain'
              label={t('dataBackup.publicDomain')}
              value={values.publicDomain}
              maxLength={2048}
              onChange={(event) => change('publicDomain', event.target.value)}
            />
          </fieldset>
          <div className='flex justify-end gap-2 border-t pt-4'>
            <Button
              type='button'
              variant='outline'
              size='sm'
              disabled={disabled || pending || !!draft || !settings.hasSecret}
              onClick={() => void test()}
            >
              <Server />
              {t('dataBackup.testConnection')}
            </Button>
            <Button
              type='submit'
              size='sm'
              disabled={disabled || pending || !draft}
            >
              <Save />
              {t('dataBackup.save')}
            </Button>
          </div>
        </form>
      )}
    </ConfigurationSection>
  )
}
