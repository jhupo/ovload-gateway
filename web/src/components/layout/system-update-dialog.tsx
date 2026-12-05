import { useEffect, useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Download, RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { systemUpdateApi, type SystemUpdateChannel, type SystemUpdateEvent } from '@/api/system-update'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog'

type Action = 'update' | 'rollback' | 'restart'
type Confirmation =
  | { action: 'update'; version: string; channel: SystemUpdateChannel }
  | { action: 'rollback' }
  | { action: 'restart'; plan: Awaited<ReturnType<typeof systemUpdateApi.restartCheck>> }

export function SystemUpdateDialog() {
  const sessionId = useIdentitySession((state) =>
    allows('security.settings.manage') ? state.session?.id : undefined
  )
  return sessionId ? <SystemUpdate key={sessionId} sessionId={sessionId} /> : null
}

function releaseLink(value: string | null | undefined) {
  if (!value) return undefined
  try {
    const url = new URL(value)
    if (url.origin === 'https://github.com' && !url.username && !url.password)
      return url.href
  } catch {
    return undefined
  }
}

function SystemUpdate({ sessionId }: { sessionId: string }) {
  const { t } = useTranslation()
  const tr = (key: string) => t('systemUpdate.' + key)
  const queryClient = useQueryClient()
  const versionKey = ['system-update', sessionId, 'version']
  const detailKey = ['system-update', sessionId, 'detail']
  const statusKey = ['system-update', sessionId, 'status']
  const [open, setOpen] = useState(false)
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null)
  const [acceptedId, setAcceptedId] = useState<string | null>(null)
  const [events, setEvents] = useState<SystemUpdateEvent[]>([])
  const watchedOperation = useRef<string | null>(null)
  const awaitingResult = acceptedId !== null &&
    !events.some((event) => event.operationId === acceptedId && event.terminal)
  const streamWanted = open || awaitingResult
  const versionQuery = useQuery({
    queryKey: versionKey,
    queryFn: ({ signal }) => systemUpdateApi.version(signal),
    staleTime: 300_000,
    refetchInterval: 300_000,
    retry: false,
  })
  const detailQuery = useQuery({
    queryKey: detailKey,
    queryFn: ({ signal }) => systemUpdateApi.detail({ signal }),
    enabled: open,
    staleTime: 30_000,
    retry: false,
  })
  const statusQuery = useQuery({
    queryKey: statusKey,
    queryFn: ({ signal }) => systemUpdateApi.status(signal),
    enabled: streamWanted,
    refetchInterval: 2_000,
    refetchIntervalInBackground: true,
    retry: false,
  })
  const version = versionQuery.data
  const detail = detailQuery.data
  const status = statusQuery.data
  const operation = status?.operation
  const operationId = !awaitingResult && operation?.status === 'running'
    ? operation.operationId
    : acceptedId ?? operation?.operationId
  const currentEvents = events.filter((event) => event.operationId === operationId)
  const lastEvent = currentEvents.at(-1)
  const running =
    (awaitingResult && operation?.operationId !== acceptedId) ||
    operation?.status === 'running'
  const supported = version?.deploymentMode === 'docker' && detail?.updateSupported
  const restartBlocked = !supported || statusQuery.isError || !status || running

  const refresh = useMutation({
    mutationFn: () => systemUpdateApi.detail({ refresh: true }),
    onSuccess: (fresh) => {
      queryClient.setQueryData(detailKey, fresh)
      void versionQuery.refetch()
      void statusQuery.refetch()
    },
  })
  const restartCheck = useMutation({
    mutationFn: systemUpdateApi.restartCheck,
    onSuccess: (plan) => setConfirmation({ action: 'restart', plan }),
  })
  const submit = useMutation({
    mutationFn: (pending: Confirmation) => {
      switch (pending.action) {
        case 'update':
          return systemUpdateApi.update(pending.version, pending.channel)
        case 'rollback':
          return systemUpdateApi.rollback()
        case 'restart':
          return systemUpdateApi.restart(pending.plan)
      }
    },
    onSuccess: (result) => {
      watchedOperation.current = result.operationId
      setAcceptedId(result.operationId)
      setConfirmation(null)
    },
    onSettled: () => { void statusQuery.refetch() },
  })

  useEffect(() => {
    if (!streamWanted) return
    return systemUpdateApi.events((event) => {
      setEvents((previous) =>
        previous.some(({ id }) => id === event.id)
          ? previous
          : [...previous, event].slice(-60)
      )
    })
  }, [streamWanted])

  useEffect(() => {
    if (operation?.status === 'running' && operation.operationId)
      watchedOperation.current = operation.operationId
  }, [operation?.operationId, operation?.status])

  const completed = (
    lastEvent?.terminal && lastEvent.step === 'completed'
  ) || (
    operation?.operationId === operationId && operation?.status === 'succeeded'
  )
  useEffect(() => {
    if (!operationId || !completed || watchedOperation.current !== operationId)
      return
    const controller = new AbortController()
    const check = async () => {
      for (let attempt = 0; attempt < 30 && !controller.signal.aborted; attempt++) {
        await new Promise((resolve) => setTimeout(resolve, attempt === 0 ? 1_500 : 1_000))
        if (controller.signal.aborted) return
        const healthy = await systemUpdateApi.healthy(controller.signal).catch(() => false)
        if (healthy && !controller.signal.aborted) {
          window.location.reload()
          return
        }
      }
    }
    void check()
    return () => controller.abort()
  }, [completed, operationId])

  function select(action: Action) {
    submit.reset()
    restartCheck.reset()
    if (action === 'restart') restartCheck.mutate()
    else if (action === 'rollback') setConfirmation({ action })
    else if (detail?.hasUpdate)
      setConfirmation({
        action,
        version: detail.latestVersion,
        channel: detail.policy.channel,
      })
  }

  const busy = submit.isPending || restartCheck.isPending
  const disabled = restartBlocked || busy || refresh.isPending || confirmation !== null
  const link = releaseLink(detail?.releaseUrl)
  const error = submit.error ?? restartCheck.error ?? refresh.error ??
    detailQuery.error ?? versionQuery.error
  const showPending = running || submit.isPending
  const badge = detail?.hasUpdate ?? version?.hasUpdate

  return (
    <Dialog open={open} onOpenChange={(next) => {
      setOpen(next)
      if (!next && !busy) setConfirmation(null)
    }}>
      <DialogTrigger asChild>
        <Button variant='ghost' size='sm' className='relative max-w-40 gap-1.5' aria-label={
          badge ? tr('available') : tr('title')
        }>
          <Download className='size-4 shrink-0' aria-hidden='true' />
          {version && <span className='hidden truncate font-mono sm:inline'>{version.version}</span>}
          {badge && <span className='absolute end-1.5 top-1.5 size-2 rounded-full bg-primary ring-2 ring-background sm:end-0.5' />}
        </Button>
      </DialogTrigger>
      <DialogContent className='sm:max-w-2xl'>
        <DialogHeader>
          <DialogTitle>{tr('title')}</DialogTitle>
          <DialogDescription>{tr('impact')}</DialogDescription>
        </DialogHeader>

        <dl className='grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm'>
          <dt className='text-muted-foreground'>{tr('currentVersion')}</dt>
          <dd className='break-all font-mono'>{version?.version ?? detail?.currentVersion ?? '—'}</dd>
          <dt className='text-muted-foreground'>Git SHA</dt>
          <dd className='break-all font-mono'>{version?.gitSha ?? '—'}</dd>
          <dt className='text-muted-foreground'>{tr('deployment')}</dt>
          <dd>{version?.deploymentModeLabel ?? '—'}</dd>
          <dt className='text-muted-foreground'>{tr('latestVersion')}</dt>
          <dd className='break-all font-mono'>{detail?.latestVersion ?? version?.latestVersion ?? '—'}</dd>
          {status?.previousVersion && (
            <>
              <dt className='text-muted-foreground'>{tr('previousVersion')}</dt>
              <dd className='break-all font-mono'>{status.previousVersion}</dd>
            </>
          )}
        </dl>

        <div className='flex flex-wrap items-center gap-2'>
          <Button type='button' variant='outline' size='sm' disabled={refresh.isPending || detailQuery.isFetching || showPending}
            onClick={() => refresh.mutate()}>
            <RefreshCw className='size-4' />
            {tr(refresh.isPending || detailQuery.isFetching ? 'checking' : 'check')}
          </Button>
          {link && <Button variant='link' size='sm' asChild>
            <a href={link} target='_blank' rel='noopener noreferrer'>{tr('releaseLink')}</a>
          </Button>}
        </div>
        {detail?.notes && (
          <section aria-label={tr('releaseNotes')} tabIndex={0}
            className='max-h-44 overflow-y-auto rounded-md border p-3 text-sm wrap-break-word whitespace-pre-wrap'>
            {detail.notes}
          </section>
        )}
        {detail?.warning && <p role='status' className='text-sm text-muted-foreground'>{detail.warning}</p>}
        {detail && !supported && <p role='status' className='text-sm text-muted-foreground'>
          {version?.deploymentMode === 'docker' ? detail.unsupportedReason : tr('dockerOnly')}
        </p>}
        {error && <p role='alert' className='text-sm text-destructive'>{error.message}</p>}
        {statusQuery.isError && <p role='status' className='text-sm text-muted-foreground'>{tr('statusUnavailable')}</p>}

        <div className='flex flex-wrap gap-2'>
          <Button type='button' disabled={disabled || !detail?.hasUpdate} onClick={() => select('update')}>{tr('update')}</Button>
          <Button type='button' variant='outline' disabled={disabled || !status?.previousVersion} onClick={() => select('rollback')}>{tr('rollback')}</Button>
          <Button type='button' variant='outline' disabled={disabled} onClick={() => select('restart')}>{tr('restart')}</Button>
        </div>

        {confirmation && (
          <div className='grid gap-2 rounded-md border p-3 text-sm'>
            <p className='font-medium'>{tr('confirm.' + confirmation.action)}</p>
            {confirmation.action === 'update' && <p className='font-mono'>{confirmation.version}</p>}
            {confirmation.action === 'restart' && confirmation.plan.incompatiblePlugins.length > 0 && (
              <ul className='list-disc space-y-1 ps-4'>
                {confirmation.plan.incompatiblePlugins.map((plugin) => (
                  <li key={plugin.instanceId}>{plugin.name} — {plugin.reason}</li>
                ))}
              </ul>
            )}
            <div className='flex flex-wrap gap-2'>
              <Button type='button' size='sm' disabled={restartBlocked || busy} onClick={() => submit.mutate(confirmation)}>
                {tr('confirmAction')}
              </Button>
              <Button type='button' size='sm' variant='outline' disabled={submit.isPending}
                onClick={() => setConfirmation(null)}>{tr('cancel')}</Button>
            </div>
          </div>
        )}

        {(showPending || currentEvents.length > 0 || operation?.error) && (
          <section className='grid gap-2'>
            <h3 className='text-sm font-medium'>{tr('progress')}</h3>
            {showPending && <p role='status' className='text-xs text-muted-foreground'>{tr('pending')}</p>}
            {currentEvents.length > 0 && (
              <ol role='log' aria-label={tr('progress')} tabIndex={0} className='max-h-44 space-y-1 overflow-y-auto rounded-md border p-3 text-sm'>
                {currentEvents.map((entry) => (
                  <li key={entry.id} className={entry.level === 'error' ? 'text-destructive' : undefined}>
                    <span className='me-2 font-mono text-xs text-muted-foreground'>{entry.atDisplay}</span>
                    {entry.step
                      ? t('systemUpdate.steps.' + entry.step, {
                          defaultValue: entry.message,
                        })
                      : entry.message}
                    {entry.step === 'failed' && (
                      <span className='block text-xs'>{entry.message}</span>
                    )}
                  </li>
                ))}
              </ol>
            )}
            {operation?.error && !lastEvent?.terminal && (
              <p role='alert' className='text-sm text-destructive'>{operation.error}</p>
            )}
          </section>
        )}
      </DialogContent>
    </Dialog>
  )
}
