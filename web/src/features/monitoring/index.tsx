import { useEffect, useMemo, useState } from 'react'
import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { Pause, RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import {
  loadMonitoring,
  openMonitoringStream,
  type MonitoringSnapshot,
  type SystemResources,
} from '@/api/monitoring'
import { observability } from '@/api/observability'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { useSettingsGroups } from '@/hooks/use-settings-options'
import { Button } from '@/components/ui/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Main } from '@/components/layout/main'
import { RequestErrorToast } from '@/components/request-error-toast'
import { ActiveRequests } from './components/active-requests'
import {
  MonitoringFilters,
  type MonitoringWindow,
} from './components/monitoring-filters'
import { ProviderThroughput } from './components/provider-throughput'
import { RequestOverview } from './components/request-overview'
import { SystemLogs } from './components/system-logs'
import { SystemStatus } from './components/system-status'

const refreshCadences = ['live', '10000', '30000', 'off'] as const
type RefreshCadence = (typeof refreshCadences)[number]

const windowSeconds: Record<MonitoringWindow, number> = {
  '1h': 3600,
  '24h': 86400,
  '7d': 604800,
  '30d': 2592000,
}

function buildMinuteRange(window: MonitoringWindow, anchorMs = Date.now()) {
  const toMs = Math.floor(anchorMs / 60_000) * 60_000
  return {
    from: new Date(toMs - windowSeconds[window] * 1000).toISOString(),
    to: new Date(toMs).toISOString(),
  }
}

export function Monitoring() {
  const owner = useIdentitySession((state) => state.session?.id)
  return <MonitoringContent key={owner ?? 'signed-out'} />
}

function MonitoringContent() {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const session = useIdentitySession((state) => state.session)
  useIdentitySession((state) => state.grants)
  const canRead = session?.audience === 'management' && allows('usage.read')
  const [window, setWindow] = useState<MonitoringWindow>('1h')
  const [cadence, setCadence] = useState<RefreshCadence>('live')
  const [logAnchorMs, setLogAnchorMs] = useState(() => Date.now())
  const [provider, setProvider] = useState('all')
  const [group, setGroup] = useState('all')
  const [activePage, setActivePage] = useState(0)
  const [activePageSize, setActivePageSize] = useState(10)
  const [pageVisible, setPageVisible] = useState(
    () => typeof document === 'undefined' || document.visibilityState !== 'hidden'
  )
  const groups = useSettingsGroups()

  useEffect(() => {
    const onVisibility = () => setPageVisible(document.visibilityState !== 'hidden')
    document.addEventListener('visibilitychange', onVisibility)
    return () => document.removeEventListener('visibilitychange', onVisibility)
  }, [])

  const isLive = cadence === 'live'
  const pollMs: number | false =
    cadence === 'off' || isLive ? false : Number(cadence)
  const summaryMs: number | false =
    cadence === 'off' ? false : isLive ? 15_000 : Math.max(Number(cadence), 15_000)

  const snapshotQueryKey = useMemo(
    () => [
      'monitoring-snapshot',
      session?.id,
      window,
      provider,
      group,
      activePage,
      activePageSize,
    ],
    [session?.id, window, provider, group, activePage, activePageSize]
  )

  const snapshot = useQuery({
    queryKey: snapshotQueryKey,
    queryFn: ({ signal }) => {
      const { from, to } = buildMinuteRange(window)
      const snapshotParams = new URLSearchParams({ from, to })
      if (provider !== 'all') snapshotParams.set('provider', provider)
      if (group !== 'all') snapshotParams.set('group_id', group)
      snapshotParams.set('active_page', String(activePage + 1))
      snapshotParams.set('active_page_size', String(activePageSize))
      return loadMonitoring(snapshotParams, signal)
    },
    enabled: canRead,
    retry: false,
    placeholderData: keepPreviousData,
    refetchInterval: pollMs,
    refetchIntervalInBackground: false,
  })

  useEffect(() => {
    if (!canRead || !isLive || !session?.id || !pageVisible) return
    const streamParams = new URLSearchParams({
      window,
      active_page: String(activePage + 1),
      active_page_size: String(activePageSize),
    })
    if (provider !== 'all') streamParams.set('provider', provider)
    if (group !== 'all') streamParams.set('group_id', group)
    const source = openMonitoringStream(streamParams)
    source.addEventListener('snapshot', (event) => {
      try {
        const next = JSON.parse((event as MessageEvent<string>).data) as MonitoringSnapshot
        queryClient.setQueryData(snapshotQueryKey, next)
        const nextPage = Math.max(0, next.activeSummary.page - 1)
        if (nextPage < activePage) {
          setActivePage(nextPage)
        }
      } catch {
        // Ignore malformed tick payloads and let next event refresh state.
      }
    })
    source.addEventListener('resources', (event) => {
      try {
        const next = JSON.parse((event as MessageEvent<string>).data) as SystemResources
        queryClient.setQueryData(['monitoring-resources', session.id], next)
      } catch {
        // Ignore malformed tick payloads and let next event refresh state.
      }
    })
    source.addEventListener('auth_error', () => {
      source.close()
    })
    return () => {
      source.close()
    }
  }, [canRead, isLive, session?.id, pageVisible, window, provider, group, activePage, activePageSize, queryClient, snapshotQueryKey])

  const clampedPage = snapshot.data
    ? Math.max(0, snapshot.data.activeSummary.page - 1)
    : activePage

  const summary = useQuery({
    queryKey: ['admin-observability', session?.id, 'monitoring', window],
    queryFn: ({ signal }) => {
      const { from, to } = buildMinuteRange(window)
      const params = new URLSearchParams({
        startTime: from,
        endTime: to,
        kind: 'errors',
      })
      return observability.dashboard(params, signal)
    },
    enabled: canRead,
    retry: false,
    placeholderData: keepPreviousData,
    refetchInterval: summaryMs,
    refetchIntervalInBackground: false,
  })

  const usageRangeParams = useMemo(() => {
    const { from, to } = buildMinuteRange(window, logAnchorMs)
    const p = new URLSearchParams({ startTime: from, endTime: to })
    if (provider !== 'all') p.set('provider', provider)
    if (group !== 'all') p.set('groupId', group)
    return p
  }, [window, provider, group, logAnchorMs])

  const usage = useQuery({
    queryKey: [
      'admin-observability',
      session?.id,
      'usage-summary',
      window,
      provider,
      group,
    ],
    queryFn: ({ signal }) => {
      const { from, to } = buildMinuteRange(window)
      const p = new URLSearchParams({ startTime: from, endTime: to })
      if (provider !== 'all') p.set('provider', provider)
      if (group !== 'all') p.set('groupId', group)
      return observability.summary(p, signal)
    },
    enabled: canRead,
    retry: false,
    placeholderData: keepPreviousData,
    refetchInterval: summaryMs,
    refetchIntervalInBackground: false,
  })

  const errorParams = useMemo(() => {
    const p = new URLSearchParams({
      startTime: new Date(
        logAnchorMs - windowSeconds[window] * 1000
      ).toISOString(),
      endTime: new Date(logAnchorMs).toISOString(),
    })
    if (provider !== 'all') p.set('provider', provider)
    if (group !== 'all') p.set('groupId', group)
    return p
  }, [window, provider, group, logAnchorMs])

  const handleManualRefresh = () => {
    setLogAnchorMs(Date.now())
    void Promise.all([snapshot.refetch(), summary.refetch(), usage.refetch()])
  }

  return (
    <>
      <Main id='content' className='flex flex-1 flex-col max-sm:gap-3 max-sm:pt-3 max-sm:[&>[data-slot=page-heading]]:pb-3'>
        <div
          data-slot='page-heading'
          className='flex flex-wrap items-center justify-between gap-3'
        >
          <div className='flex items-center gap-3'>
            {/* ai-design-check-ignore-next-line use-shared-looks -- Existing page heading; the project has no shared Heading component. */}
            <h1 className='text-2xl font-bold tracking-tight text-balance'>
              {t('monitoring.title')}
            </h1>
          </div>
          <div className='ms-auto flex min-w-0 flex-wrap items-center gap-2'>
            <MonitoringFilters
              provider={provider}
              group={group}
              groups={groups}
              onProviderChange={(value) => {
                setActivePage(0)
                setProvider(value)
              }}
              onGroupChange={(value) => {
                setActivePage(0)
                setGroup(value)
              }}
              window={window}
              onWindowChange={(value) => {
                setLogAnchorMs(Date.now())
                setWindow(value)
              }}
            />
            <div className='ms-auto flex shrink-0 items-center gap-2'>
              <Select
                value={cadence}
                onValueChange={(value: RefreshCadence) => setCadence(value)}
              >
                <SelectTrigger
                  size='sm'
                  aria-label={t('adminObservability.refreshCadence')}
                  className='w-28 bg-card text-xs'
                >
                  <span className='flex items-center gap-1.5 truncate'>
                    {cadence === 'off' ? (
                      <Pause className='size-3 text-muted-foreground' />
                    ) : (
                      <span className='relative flex size-2'>
                        <span className='absolute inline-flex h-full w-full animate-ping rounded-full bg-emerald-400 opacity-75' />
                        <span className='relative inline-flex size-2 rounded-full bg-emerald-500' />
                      </span>
                    )}
                    <SelectValue />
                  </span>
                </SelectTrigger>
                <SelectContent>
                  {refreshCadences.map((value) => (
                    <SelectItem key={value} value={value}>
                      {value === 'off'
                        ? t('adminObservability.refreshOff')
                        : value === 'live'
                          ? t('adminObservability.liveStream')
                          : t('adminObservability.refreshEvery', {
                              seconds: Number(value) / 1000,
                            })}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <Button
                size='icon-sm'
                variant='outline'
                aria-label={t('adminObservability.refresh')}
                disabled={!canRead || summary.isFetching || usage.isFetching}
                onClick={handleManualRefresh}
              >
                <RefreshCw
                  className={`size-4 ${snapshot.isFetching ? 'animate-spin' : ''}`}
                />
              </Button>
            </div>
          </div>
        </div>
        {!canRead ? (
          <RequestErrorToast persistent message={t('adminObservability.forbidden')} />
        ) : (
          <div
            data-testid='monitoring-content'
            className='flex min-w-0 flex-col gap-4 sm:gap-5'
          >
            {snapshot.isError && (
              <RequestErrorToast
                message={snapshot.error.message}
                retry={() => void snapshot.refetch()}
              />
            )}
            {usage.isError && (
              <RequestErrorToast
                message={usage.error.message}
                retry={() => void usage.refetch()}
              />
            )}
            {summary.isError && (
              <RequestErrorToast
                message={summary.error.message}
                retry={() => void summary.refetch()}
              />
            )}
            <RequestOverview data={usage.data} rangeParams={usageRangeParams} />
            <div className='grid min-w-0 grid-cols-1 gap-4 sm:gap-5 xl:grid-cols-[minmax(360px,1fr)_minmax(460px,1.65fr)]'>
              <ActiveRequests
                rows={snapshot.data?.active}
                summary={snapshot.data?.activeSummary}
                page={clampedPage}
                size={activePageSize}
                onPageChange={setActivePage}
                onPageSizeChange={(value) => {
                  setActivePageSize(value)
                  setActivePage(0)
                }}
              />
              <ProviderThroughput data={snapshot.data} />
            </div>
            <SystemStatus
              capacity={summary.data?.capacityInfo}
              refetchInterval={pollMs}
            />
            <SystemLogs
              key={`${window}:${provider}:${group}`}
              owner={session?.id}
              params={errorParams}
              enabled={canRead}
            />
          </div>
        )}
      </Main>
    </>
  )
}
