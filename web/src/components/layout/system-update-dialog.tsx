import { RequestErrorToast } from '@/components/request-error-toast'
import { useEffect, useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import {
  ArrowRight,
  Check,
  Copy,
  Download,
  ExternalLink,
  Loader2,
  RefreshCw,
  RotateCcw,
  RotateCw,
  XCircle,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import {
  systemUpdateApi,
  systemUpdateChannels,
  type SystemUpdateChannel,
  type SystemUpdateEvent,
} from '@/api/system-update'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'

type Action = 'update' | 'rollback' | 'restart'
type Confirmation =
  | { action: 'update'; version: string; channel: SystemUpdateChannel }
  | { action: 'rollback' }
  | {
      action: 'restart'
      plan: Awaited<ReturnType<typeof systemUpdateApi.restartCheck>>
    }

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

function formatVersionTag(value: string | null | undefined) {
  if (!value) return '—'
  return value.startsWith('v') ? value : `v${value}`
}

function shortSha(sha: string | null | undefined) {
  if (!sha || sha === 'unknown') return null
  return sha.slice(0, 7)
}

function SystemUpdate({ sessionId }: { sessionId: string }) {
  const { t } = useTranslation()
  const tr = (key: string, options?: Record<string, unknown>) =>
    t('systemUpdate.' + key, options)
  const queryClient = useQueryClient()
  const versionKey = ['system-update', sessionId, 'version']
  const statusKey = ['system-update', sessionId, 'status']
  const [open, setOpen] = useState(false)
  const [channel, setChannel] = useState<SystemUpdateChannel>()
  const detailKey = ['system-update', sessionId, 'detail', channel] as const
  const [copiedCommand, setCopiedCommand] = useState(false)
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null)
  const [acceptedId, setAcceptedId] = useState<string | null>(null)
  const [events, setEvents] = useState<SystemUpdateEvent[]>([])
  const watchedOperation = useRef<string | null>(null)
  const awaitingResult =
    acceptedId !== null &&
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
    queryFn: ({ signal }) => systemUpdateApi.detail({ channel, signal }),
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
  const operationId =
    !awaitingResult && operation?.status === 'running'
      ? operation.operationId
      : acceptedId ?? operation?.operationId
  const currentEvents = events.filter(
    (event) => event.operationId === operationId
  )
  const lastEvent = currentEvents.at(-1)
  const running =
    (awaitingResult && operation?.operationId !== acceptedId) ||
    operation?.status === 'running'
  const isDocker = version?.deploymentMode === 'docker'
  const supported = Boolean(detail?.updateSupported)
  const restartBlocked = !supported || statusQuery.isError || !status || running
  const dockerUpgradeCommand = 'docker compose pull && docker compose up -d'

  const refresh = useMutation({
    onError: undefined,
    mutationFn: (selected: SystemUpdateChannel | undefined) =>
      systemUpdateApi.detail({ channel: selected, refresh: true }),
    onSuccess: (fresh, selected) => {
      queryClient.setQueryData(
        ['system-update', sessionId, 'detail', selected],
        fresh
      )
      void versionQuery.refetch()
      void statusQuery.refetch()
    },
  })
  const restartCheck = useMutation({
    onError: undefined,
    mutationFn: systemUpdateApi.restartCheck,
    onSuccess: (plan) => setConfirmation({ action: 'restart', plan }),
  })
  const submit = useMutation({
    onError: undefined,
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
    onSettled: () => {
      void statusQuery.refetch()
    },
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

  const completed =
    (lastEvent?.terminal && lastEvent.step === 'completed') ||
    (operation?.operationId === operationId &&
      operation?.status === 'succeeded')
  useEffect(() => {
    if (
      !operationId ||
      !completed ||
      watchedOperation.current !== operationId
    )
      return
    const controller = new AbortController()
    const check = async () => {
      for (
        let attempt = 0;
        attempt < 30 && !controller.signal.aborted;
        attempt++
      ) {
        await new Promise((resolve) =>
          setTimeout(resolve, attempt === 0 ? 1_500 : 1_000)
        )
        if (controller.signal.aborted) return
        const healthy = await systemUpdateApi
          .healthy(controller.signal)
          .catch(() => false)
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
  const disabled =
    restartBlocked || busy || refresh.isPending || confirmation !== null
  const link = releaseLink(detail?.releaseUrl)
  const error =
    submit.error ??
    restartCheck.error ??
    refresh.error ??
    detailQuery.error ??
    versionQuery.error
  const showPending = running || submit.isPending
  const updateAvailable = detail?.hasUpdate ?? (channel ? undefined : version?.hasUpdate)
  const hasUpdate = Boolean(updateAvailable)
  const currentVersion =
    status?.currentVersion ?? detail?.currentVersion ?? version?.version
  const latestVersion =
    detail?.latestVersion ?? (channel ? undefined : version?.latestVersion)
  const channelLabel = tr('channel')
  const gitSha = shortSha(version?.gitSha)
  const checking = refresh.isPending || detailQuery.isFetching
  const showProgress =
    showPending || currentEvents.length > 0

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        setOpen(next)
        if (!next && !busy) setConfirmation(null)
      }}
    >
      <DialogTrigger asChild>
        <Button
          variant='ghost'
          size='sm'
          className='relative max-w-40 gap-1.5'
          aria-label={hasUpdate ? tr('available') : tr('title')}
        >
          <Download className='size-4 shrink-0' aria-hidden='true' />
          {version && (
            <span className='hidden truncate font-mono sm:inline'>
              {version.version}
            </span>
          )}
          {hasUpdate && (
            <span
              aria-hidden='true'
              className='size-1.5 shrink-0 rounded-full bg-emerald-500'
            />
          )}
        </Button>
      </DialogTrigger>

      <DialogContent className='flex h-[min(85dvh,30rem)] flex-col gap-0 p-0 sm:max-w-xl'>
        <DialogHeader className='flex-row flex-wrap items-center justify-between gap-3 border-b px-5 py-3.5 pe-14 text-start'>
          <div className='flex min-w-0 flex-wrap items-center gap-2.5'>
            <DialogTitle className='text-base font-semibold'>
              {tr('title')}
            </DialogTitle>
            <DialogDescription className='sr-only'>
              {tr('title')}
            </DialogDescription>
            {showPending ? (
              <span className='inline-flex items-center gap-1.5 rounded-full bg-[var(--badge-info)] px-2.5 py-0.5 text-xs font-medium text-[var(--badge-info-foreground)]'>
                <span className='size-1.5 animate-pulse rounded-full bg-current' />
                {tr('updating')}
              </span>
            ) : hasUpdate ? (
              <span className='inline-flex items-center gap-1.5 rounded-full bg-[var(--badge-success)] px-2.5 py-0.5 text-xs font-medium text-[var(--badge-success-foreground)]'>
                <span className='size-1.5 rounded-full bg-current' />
                {tr('newVersionBadge')}
              </span>
            ) : updateAvailable === false ? (
              <span className='inline-flex items-center rounded-full bg-muted px-2.5 py-0.5 text-xs font-medium text-muted-foreground'>
                {tr('upToDate')}
              </span>
            ) : null}
          </div>
          <Button
            type='button'
            variant='outline'
            size='sm'
            className='h-8 gap-1.5 px-2.5 text-xs'
            disabled={checking || showPending}
            onClick={() => refresh.mutate(channel)}
          >
            <RefreshCw
              className={cn('size-3.5', checking && 'animate-spin')}
              aria-hidden='true'
            />
            {tr(checking ? 'checking' : 'check')}
          </Button>
        </DialogHeader>

        <div className='min-h-24 flex-1 space-y-4 overflow-y-auto overscroll-contain p-5'>
          <div className='flex flex-wrap items-center justify-between gap-2'>
            <Select
              value={channel ?? detail?.policy.channel ?? ''}
              disabled={
                refresh.isPending || showPending || busy || confirmation !== null
              }
              onValueChange={(value) => {
                const next = systemUpdateChannels.find((option) => option === value)
                if (!next) return
                refresh.reset()
                setChannel(next)
              }}
            >
              <SelectTrigger size='sm' aria-label={channelLabel}>
                <SelectValue placeholder={channelLabel} />
              </SelectTrigger>
              <SelectContent>
                {systemUpdateChannels.map((option) => (
                  <SelectItem key={option} value={option}>
                    {option}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            {status?.needRestart && (
              <span role='status' className='text-xs font-medium text-muted-foreground'>
                {tr('restartRequired')}
              </span>
            )}
          </div>
          {/* Hero Version Card */}
          <div className='rounded-xl border border-border bg-muted/40 p-4'>
            {hasUpdate ? (
              <div className='flex items-end justify-between gap-3'>
                <div className='min-w-0'>
                  <div className='text-xs text-muted-foreground'>
                    {tr('currentVersion')}
                  </div>
                  <div className='mt-0.5 font-mono text-xl leading-none font-semibold tracking-tight tabular-nums'>
                    {formatVersionTag(currentVersion)}
                  </div>
                </div>
                <ArrowRight
                  className='mb-0.5 size-4 shrink-0 text-muted-foreground'
                  aria-hidden='true'
                />
                <div className='min-w-0 text-end'>
                  <div className='text-xs font-medium text-[var(--badge-success-foreground)]'>
                    {tr('latestVersion')}
                  </div>
                  <div className='mt-0.5 font-mono text-xl leading-none font-bold tracking-tight text-[var(--badge-success-foreground)] tabular-nums'>
                    {formatVersionTag(latestVersion)}
                  </div>
                </div>
              </div>
            ) : (
              <div className='flex items-center justify-between gap-4'>
                <div className='min-w-0'>
                  <div className='text-xs text-muted-foreground'>
                    {tr('currentVersion')}
                  </div>
                  <div className='mt-0.5 flex items-baseline gap-2'>
                    <span className='font-mono text-2xl font-bold tracking-tight tabular-nums'>
                      {formatVersionTag(currentVersion)}
                    </span>
                    {gitSha && (
                      <span className='font-mono text-xs text-muted-foreground'>
                        {gitSha}
                      </span>
                    )}
                  </div>
                </div>
                {version?.deploymentModeLabel && (
                  <div className='text-end'>
                    <div className='text-xs text-muted-foreground'>
                      {tr('deployment')}
                    </div>
                    <div className='mt-1 inline-flex items-center rounded-md border border-border bg-card px-2 py-0.5 text-xs font-medium'>
                      {version.deploymentModeLabel}
                    </div>
                  </div>
                )}
              </div>
            )}

            {(hasUpdate || status?.previousVersion || (hasUpdate && gitSha)) && (
              <div className='mt-3 flex flex-wrap items-center gap-2 border-t border-border/80 pt-2.5 text-xs text-muted-foreground'>
                {version?.deploymentModeLabel && (
                  <span className='rounded-md border border-border bg-card px-2 py-0.5'>
                    {version.deploymentModeLabel}
                  </span>
                )}
                {gitSha && (
                  <span className='rounded-md border border-border bg-card px-2 py-0.5 font-mono'>
                    SHA {gitSha}
                  </span>
                )}
                {status?.previousVersion && (
                  <span className='rounded-md border border-border bg-card px-2 py-0.5 font-mono'>
                    {tr('previousVersion')} {formatVersionTag(status.previousVersion)}
                  </span>
                )}
              </div>
            )}
          </div>

          {/* Release Notes */}
          {!showProgress && (detail?.notes || link) && (
            <section
              aria-label={tr('releaseNotes')}
              className='overflow-hidden rounded-xl border border-border'
            >
              <div className='flex items-center justify-between gap-2 border-b border-border bg-muted/40 px-3.5 py-2 text-xs'>
                <span className='font-medium'>
                  {tr('releaseNotes')}
                  {latestVersion ? ` · ${formatVersionTag(latestVersion)}` : ''}
                </span>
                {link && (
                  <a
                    href={link}
                    target='_blank'
                    rel='noopener noreferrer'
                    className='inline-flex items-center gap-1 font-medium text-[var(--badge-info-foreground)] hover:underline'
                  >
                    GitHub
                    <ExternalLink className='size-3' aria-hidden='true' />
                  </a>
                )}
              </div>
              {detail?.notes && (
                <div
                  tabIndex={0}
                  className='max-h-44 overflow-y-auto px-3.5 py-3 text-xs leading-relaxed break-words whitespace-pre-wrap text-muted-foreground'
                >
                  {detail.notes}
                </div>
              )}
            </section>
          )}

          {/* Visual Stepper Progress */}
          {showProgress && (
            <section className='space-y-3 rounded-xl border border-border p-4'>
              <div className='flex items-center justify-between gap-2 text-xs'>
                <span className='font-semibold'>{tr('progress')}</span>
                {showPending && (
                  <span className='inline-flex items-center gap-1.5 text-[var(--badge-info-foreground)]'>
                    <Loader2 className='size-3.5 animate-spin' />
                    {tr('updating')}
                  </span>
                )}
              </div>
              {currentEvents.length > 0 ? (
                <ol
                  role='log'
                  aria-label={tr('progress')}
                  tabIndex={0}
                  className='max-h-48 space-y-2.5 overflow-y-auto text-xs'
                >
                  {currentEvents.map((entry, idx) => {
                    const isLast = idx === currentEvents.length - 1
                    const isError = entry.level === 'error'
                    const isDone =
                      entry.step === 'completed' ||
                      (!isLast && !isError)
                    const isActive = isLast && !entry.terminal && showPending
                    return (
                      <li
                        key={entry.id}
                        className={cn(
                          'flex items-start justify-between gap-3',
                          isError && 'text-destructive'
                        )}
                      >
                        <div className='flex min-w-0 items-start gap-2'>
                          <span
                            className={cn(
                              'mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full',
                              isError
                                ? 'bg-[var(--badge-danger)] text-[var(--badge-danger-foreground)]'
                                : isDone
                                  ? 'bg-[var(--badge-success)] text-[var(--badge-success-foreground)]'
                                  : isActive
                                    ? 'bg-[var(--badge-info)] text-[var(--badge-info-foreground)]'
                                    : 'bg-muted text-muted-foreground'
                            )}
                          >
                            {isError ? (
                              <XCircle className='size-3' />
                            ) : isDone ? (
                              <Check className='size-3' />
                            ) : (
                              <span className='size-1.5 animate-pulse rounded-full bg-current' />
                            )}
                          </span>
                          <div className='min-w-0'>
                            <div className={cn(isActive && 'font-medium')}>
                              {entry.step
                                ? t('systemUpdate.steps.' + entry.step, {
                                    defaultValue: entry.message,
                                  })
                                : entry.message}
                            </div>
                            {entry.step === 'failed' &&
                              entry.message &&
                              entry.message !==
                                'Docker operation failed. Check the updater logs' && (
                                <div className='mt-0.5 text-[11px] opacity-85'>
                                  {entry.message}
                                </div>
                              )}
                          </div>
                        </div>
                        <span className='shrink-0 font-mono text-[11px] text-muted-foreground tabular-nums'>
                          {entry.atDisplay}
                        </span>
                      </li>
                    )
                  })}
                </ol>
              ) : (
                showPending && (
                  <p role='status' className='text-xs text-muted-foreground'>
                    {tr('pending')}
                  </p>
                )
              )}
            </section>
          )}

          {operation?.error && !lastEvent?.terminal && <RequestErrorToast message={operation.error} />}
          {detail?.warning && <RequestErrorToast warning message={detail.warning} />}
          {detail && isDocker && !supported && (
            <section className='overflow-hidden rounded-xl border border-border'>
              <div className='flex items-center justify-between gap-2 border-b border-border bg-muted/40 px-3.5 py-2 text-xs'>
                <span className='font-medium'>{tr('dockerCommand')}</span>
                <Button
                  type='button'
                  variant='ghost'
                  size='sm'
                  className='h-6 gap-1 px-2 text-xs'
                  onClick={() => {
                    void navigator.clipboard.writeText(dockerUpgradeCommand)
                    setCopiedCommand(true)
                    window.setTimeout(() => setCopiedCommand(false), 1_500)
                  }}
                >
                  {copiedCommand ? (
                    <Check className='size-3 text-emerald-500' aria-hidden='true' />
                  ) : (
                    <Copy className='size-3' aria-hidden='true' />
                  )}
                  {tr(copiedCommand ? 'copied' : 'copy')}
                </Button>
              </div>
              <pre className='overflow-x-auto px-3.5 py-2.5 font-mono text-xs text-muted-foreground'>
                <code>{dockerUpgradeCommand}</code>
              </pre>
            </section>
          )}
          {detail && !supported && detail.unsupportedReason && (
            <p role='status' className='text-xs text-muted-foreground'>
              {detail.unsupportedReason}
            </p>
          )}
          {error && <RequestErrorToast message={error.message} />}
          {statusQuery.isError && (
            <RequestErrorToast message={tr('statusUnavailable')} retry={statusQuery.refetch} busy={statusQuery.isFetching} />
          )}

          {/* Compact Inline Confirmation */}
          {confirmation && (
            <div className='flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border bg-muted/50 px-3.5 py-2.5 text-xs'>
              <div className='min-w-0 space-y-1'>
                <p className='font-medium'>
                  {tr('confirm.' + confirmation.action)}
                  {confirmation.action === 'update' && (
                    <span className='ms-1.5 font-mono'>
                      {formatVersionTag(confirmation.version)}
                    </span>
                  )}
                </p>
                {confirmation.action === 'restart' &&
                  confirmation.plan.incompatiblePlugins.length > 0 && (
                    <ul className='list-disc space-y-0.5 ps-4 text-muted-foreground'>
                      {confirmation.plan.incompatiblePlugins.map((plugin) => (
                        <li key={plugin.instanceId}>
                          {plugin.name} — {plugin.reason}
                        </li>
                      ))}
                    </ul>
                  )}
              </div>
              <div className='flex shrink-0 items-center gap-2'>
                <Button
                  type='button'
                  size='sm'
                  variant='outline'
                  className='h-7 px-2.5 text-xs'
                  disabled={submit.isPending}
                  onClick={() => setConfirmation(null)}
                >
                  {tr('cancel')}
                </Button>
                <Button
                  type='button'
                  size='sm'
                  className='h-7 px-3 text-xs'
                  disabled={restartBlocked || busy}
                  onClick={() => submit.mutate(confirmation)}
                >
                  {tr('confirmAction')}
                </Button>
              </div>
            </div>
          )}
        </div>

        {(!isDocker || supported) && (
          <div className='flex flex-wrap items-center justify-between gap-3 border-t border-border bg-muted/40 px-5 py-3.5'>
            <div className='flex flex-wrap items-center gap-2'>
              <Button
                type='button'
                variant='outline'
                size='sm'
                className='h-8 gap-1.5 text-xs'
                disabled={disabled || !status?.previousVersion}
                onClick={() => select('rollback')}
              >
                <RotateCcw className='size-3.5' aria-hidden='true' />
                {tr('rollback')}
              </Button>
              <Button
                type='button'
                variant='outline'
                size='sm'
                className='h-8 gap-1.5 text-xs'
                disabled={disabled}
                onClick={() => select('restart')}
              >
                <RotateCw className='size-3.5' aria-hidden='true' />
                {tr('restart')}
              </Button>
            </div>
            <Button
              type='button'
              size='sm'
              className='h-8 gap-1.5 px-4 text-xs'
              disabled={disabled || !detail?.hasUpdate}
              onClick={() => select('update')}
            >
              <Download className='size-3.5' aria-hidden='true' />
              {showPending
                ? tr('updating')
                : checking
                  ? tr('checking')
                  : detail?.hasUpdate
                  ? tr('updateTo', { version: detail.latestVersion })
                  : tr(detail ? 'upToDate' : 'update')}
            </Button>
          </div>
        )}
      </DialogContent>
    </Dialog>
  )
}
