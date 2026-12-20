import { RequestErrorToast } from '@/components/request-error-toast'
import { useEffect, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useBlocker } from '@tanstack/react-router'
import {
  CalendarClock,
  Download,
  HardDrive,
  LoaderCircle,
  Save,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  backups,
  type BackupSchedule,
  type BackupSettings,
  type BackupStorage,
  type ImageStorage,
} from '@/api/backups'
import { ApiError } from '@/api/errors'
import {
  allows,
  hasIdentitySession,
  useIdentitySession,
} from '@/stores/identity-session'
import { downloadBlob } from '@/lib/download'
import { Button } from '@/components/ui/button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { QueryState } from '@/components/query-state'
import { MobileSettingsActions } from '@/components/settings-actions'
import TabsVertical from '@/components/shadcn-space/tabs/tabs-06'
import { BackupRecords } from './backup-records'
import { ImageStorageSettings } from './image-storage'
import { ScheduleSettings } from './schedule-settings'
import { StorageSettings } from './storage-settings'

export function DataBackup() {
  const owner = useIdentitySession((state) => state.session?.id)
  return <BackupWorkspace key={owner ?? 'signed-out'} />
}
function BackupWorkspace() {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`liveInfrastructure.${key}`)
  const owner = useIdentitySession((state) => state.session?.id)
  useIdentitySession((state) => state.grants)
  const permitted = allows('security.settings.manage')
  const client = useQueryClient()
  const [tab, setTab] = useState('storage')
  const [pendingCount, setPendingCount] = useState(0)
  const [exporting, setExporting] = useState(false)
  const download = useRef<AbortController | null>(null)
  const storageForm = useRef<HTMLFormElement>(null)
  const imageForm = useRef<HTMLFormElement>(null)
  const scheduleForm = useRef<HTMLFormElement>(null)
  const busy = pendingCount > 0 || exporting
  useEffect(() => () => download.current?.abort(), [permitted])

  function onBusyChange(pending: boolean) {
    setPendingCount((count) => count + (pending ? 1 : -1))
  }

  async function exportBackup() {
    if (!owner || !permitted || busy || download.current) return
    const request = new AbortController()
    download.current = request
    setExporting(true)
    try {
      const archive = await backups.export(request.signal)
      if (request.signal.aborted || !allows('security.settings.manage')) return
      const stamp = new Date().toISOString().slice(0, 19).replaceAll(':', '-')
      downloadBlob(`ovload-${stamp}.sql.gz`, archive)
    } catch (error) {
      if (
        !request.signal.aborted &&
        useIdentitySession.getState().session?.id === owner
      )
        toast.error(
          error instanceof ApiError
            ? error.message
            : t('dataBackup.exportFailed')
        )
    } finally {
      download.current = null
      setExporting(false)
    }
  }

  const [storageDraft, setStorageDraft] = useState<BackupStorage | null>(null)
  const [imageDraft, setImageDraft] = useState<ImageStorage | null>(null)
  const [scheduleDraft, setScheduleDraft] = useState<BackupSchedule | null>(
    null
  )
  const storageDirty = storageDraft !== null || imageDraft !== null
  const scheduleDirty = scheduleDraft !== null
  const blocker = useBlocker({
    shouldBlockFn: () =>
      hasIdentitySession() && (busy || storageDirty || scheduleDirty),
    enableBeforeUnload: busy || storageDirty || scheduleDirty,
    withResolver: true,
  })
  const query = useQuery({
    queryKey: ['backup-settings', owner],
    queryFn: ({ signal }) => backups.settings(signal),
    enabled: !!owner && permitted,
    retry: false,
    gcTime: 0,
  })
  function onSaved(settings: BackupSettings) {
    if (useIdentitySession.getState().session?.id === owner)
      client.setQueryData(['backup-settings', owner], settings)
  }
  const canSave =
    permitted &&
    !!query.data &&
    !busy &&
    (tab === 'storage' ? storageDirty : scheduleDirty)
  function save() {
    if (!canSave) return
    if (tab === 'storage') {
      if (storageDraft) storageForm.current?.requestSubmit()
      if (imageDraft) imageForm.current?.requestSubmit()
    } else if (scheduleDraft) {
      scheduleForm.current?.requestSubmit()
    }
  }
  const saveButton = (
    <Button type='button' size='sm' disabled={!canSave} onClick={save}>
      <Save aria-hidden='true' />
      {t('dataBackup.save')}
    </Button>
  )
  const date = (value: string | null) =>
    value
      ? new Intl.DateTimeFormat(i18n.language, {
          dateStyle: 'short',
          timeStyle: 'short',
          timeZone: query.data?.scheduleTimezone || 'UTC',
        }).format(new Date(value))
      : '\u2014'
  return (
    <>
      <Header fixed className='bg-background' />
      <Main id='content' fixed className={permitted ? 'pb-24 md:pb-6' : undefined}>
        <div
          data-slot='page-heading'
          className='flex min-w-0 shrink-0 flex-wrap items-center gap-2 sm:gap-3'
        >
          <h1 className='me-auto text-lg font-semibold min-[360px]:text-xl sm:text-2xl'>
            {t('dataBackup.title')}
          </h1>
          {permitted && (
            <Button
              size='sm'
              variant='outline'
              className='max-[360px]:size-9 max-[360px]:p-0'
              disabled={busy}
              aria-label={t(
                exporting ? 'dataBackup.exporting' : 'dataBackup.export'
              )}
              onClick={() => void exportBackup()}
            >
              {exporting ? (
                <LoaderCircle className='animate-spin' />
              ) : (
                <Download />
              )}
              <span className='max-[400px]:hidden'>
                {t(exporting ? 'dataBackup.exporting' : 'dataBackup.export')}
              </span>
              <span className='max-[360px]:hidden min-[400px]:hidden'>
                {t(exporting ? 'dataBackup.exporting' : 'dataBackup.download')}
              </span>
            </Button>
          )}
          {permitted && <div className='hidden md:block'>{saveButton}</div>}
        </div>
        {!permitted ? (
          <RequestErrorToast persistent message={tr('permissionRequired')} />
        ) : !query.data ? (
          <QueryState
            variant='form'
            error={query.error}
            retry={query.refetch}
            busy={query.isFetching}
          />
        ) : (
          owner && (
            <TabsVertical
              value={tab}
              onValueChange={setTab}
              label={t('dataBackup.title')}
              navigationClassName='max-sm:[&_[role=tab]]:px-2 max-[360px]:[&_[role=tab]_svg]:hidden'
              items={[
                {
                  id: 'storage',
                  label: t('dataBackup.storageTab'),
                  icon: HardDrive,
                  disabled: busy,
                },
                {
                  id: 'schedule',
                  label: t('dataBackup.scheduleTab'),
                  icon: CalendarClock,
                  disabled: busy,
                },
              ]}
            >
              <div className='@container/backup min-w-0 space-y-5'>
                {tab === 'storage' ? (
                  <>
                    <StorageSettings
                      formRef={storageForm}
                      settings={query.data}
                      owner={owner}
                      disabled={busy}
                      draft={storageDraft}
                      onDraftChange={setStorageDraft}
                      onSaved={onSaved}
                      onBusyChange={onBusyChange}
                    />
                    <ImageStorageSettings
                      formRef={imageForm}
                      owner={owner}
                      disabled={busy}
                      draft={imageDraft}
                      onDraftChange={setImageDraft}
                      onBusyChange={onBusyChange}
                    />
                  </>
                ) : (
                  <>
                    <ScheduleSettings
                      formRef={scheduleForm}
                      settings={query.data}
                      owner={owner}
                      disabled={busy}
                      draft={scheduleDraft}
                      onDraftChange={setScheduleDraft}
                      onSaved={onSaved}
                      onBusyChange={onBusyChange}
                    />
                    <dl className='flex flex-wrap gap-6 text-sm'>
                      <div>
                        <dt className='text-muted-foreground'>
                          {tr('nextRun')}
                        </dt>
                        <dd>{date(query.data.nextRunAt)}</dd>
                      </div>
                      <div>
                        <dt className='text-muted-foreground'>
                          {tr('lastVerified')}
                        </dt>
                        <dd>{date(query.data.lastVerifiedAt)}</dd>
                      </div>
                    </dl>
                    <BackupRecords
                      owner={owner}
                      settings={query.data}
                      disabled={busy || storageDirty || scheduleDirty}
                      onBusyChange={onBusyChange}
                    />
                  </>
                )}
              </div>
            </TabsVertical>
          )
        )}
        <ConfirmDialog
          open={blocker.status === 'blocked'}
          onOpenChange={(open) => {
            if (!open) blocker.reset?.()
          }}
          title={tr('discard')}
          desc={<span className='sr-only'>{tr('discard')}</span>}
          confirmText={tr('discard')}
          destructive
          handleConfirm={() => blocker.proceed?.()}
        />
      </Main>
      {permitted && <MobileSettingsActions>{saveButton}</MobileSettingsActions>}
    </>
  )
}
