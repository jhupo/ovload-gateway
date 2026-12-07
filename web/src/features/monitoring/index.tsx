import { useMemo, useState } from 'react'
import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { Pause, RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { loadMonitoring } from '@/api/monitoring'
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
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { ProfileDropdown } from '@/components/profile-dropdown'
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

const refreshCadences = ['1000', '2000', '5000', '10000', '30000', 'off'] as const
type RefreshCadence = (typeof refreshCadences)[number]

const windowSeconds: Record<MonitoringWindow, number> = {
  '1h': 3600,
  '24h': 86400,
  '7d': 604800,
  '30d': 2592000,
}

function buildRange(window: MonitoringWindow) {
  const now = Date.now()
  return {
    from: new Date(now - windowSeconds[window] * 1000).toISOString(),
    to: new Date(now).toISOString(),
  }
}

export function Monitoring() {
  const owner = useIdentitySession((state) => state.session?.id)
  return <MonitoringContent key={owner ?? 'signed-out'} />
}

function MonitoringContent() {
  const { t } = useTranslation()
  const session = useIdentitySession((state) => state.session)
  useIdentitySession((state) => state.grants)
  const canRead = session?.audience === 'management' && allows('usage.read')
  const [window, setWindow] = useState<MonitoringWindow>('1h')
  const [cadence, setCadence] = useState<RefreshCadence>('2000')
  const [logAnchorMs, setLogAnchorMs] = useState(() => Date.now())
  const [provider, setProvider] = useState('all')
  const [group, setGroup] = useState('all')
  const [activePage, setActivePage] = useState(0)
  const [activePageSize, setActivePageSize] = useState(10)
  const groups = useSettingsGroups()

  const liveMs: number | false = cadence === 'off' ? false : Number(cadence)
  const summaryMs: number | false =
    liveMs === false ? false : Math.max(liveMs * 2, 15_000)

  const snapshot = useQuery({
    queryKey: [
      'monitoring-snapshot',
      session?.id,
      window,
      provider,
      group,
      activePage,
      activePageSize,
    ],
    queryFn: ({ signal }) => {
      const { from, to } = buildRange(window)
      const snapshotParams = new URLSearchParams({ from, to })
      if (provider !== 'all') snapshotParams.set('provider', provider)
      if (group !== 'all') snapshotParams.set('group_id', group)
      snapshotParams.set('active_page', String(activePage + 1))
      snapshotParams.set('active_page_size', String(activePageSize))
      return loadMonitoring(snapshotParams, signal)
    },
    enabled: canRead,
    retry: false,
    refetchInterval: liveMs,
    refetchIntervalInBackground: false,
    placeholderData: keepPreviousData,
  })

  const summary = useQuery({
    queryKey: ['admin-observability', session?.id, 'monitoring', window],
    queryFn: ({ signal }) => {
      const { from, to } = buildRange(window)
      const params = new URLSearchParams({
        startTime: from,
        endTime: to,
        kind: 'errors',
      })
      return observability.dashboard(params, signal)
    },
    enabled: canRead,
    retry: false,
    refetchInterval: summaryMs,
    refetchIntervalInBackground: false,
    placeholderData: keepPreviousData,
  })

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
      const { from, to } = buildRange(window)
      const p = new URLSearchParams({ startTime: from, endTime: to })
      if (provider !== 'all') p.set('provider', provider)
      if (group !== 'all') p.set('groupId', group)
      return observability.summary(p, signal)
    },
    enabled: canRead,
    retry: false,
    refetchInterval: summaryMs,
    refetchIntervalInBackground: false,
    placeholderData: keepPreviousData,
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
      <Header fixed className='bg-background'>
        <ProfileDropdown />
      </Header>
      <Main id='content' className='flex flex-1 flex-col'>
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
          <div className='flex w-full flex-col gap-2 sm:w-auto sm:flex-row sm:items-center'>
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
                setWindow(value)
              }}
            />
            <div className='flex items-center gap-2'>
              <Select
                value={cadence}
                onValueChange={(value: RefreshCadence) => setCadence(value)}
              >
                <SelectTrigger
                  aria-label={t('adminObservability.refreshCadence')}
                  className='h-9 flex-1 bg-card text-xs sm:w-28 sm:flex-none'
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
                        : t(
                            Number(value) <= 5000
                              ? 'adminObservability.liveRefreshEvery'
                              : 'adminObservability.refreshEvery',
                            { seconds: Number(value) / 1000 }
                          )}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <Button
                size='icon'
                variant='outline'
                className='shrink-0'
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
          <p role='alert'>{t('adminObservability.forbidden')}</p>
        ) : (
          <div
            data-testid='monitoring-content'
            className='flex min-w-0 flex-col gap-4 sm:gap-5'
          >
            {snapshot.isError && (
              <LoadError
                message={snapshot.error.message}
                retry={() => void snapshot.refetch()}
              />
            )}
            {usage.isError && (
              <LoadError
                message={usage.error.message}
                retry={() => void usage.refetch()}
              />
            )}
            {summary.isError && (
              <LoadError
                message={summary.error.message}
                retry={() => void summary.refetch()}
              />
            )}
            <RequestOverview data={usage.data} snapshot={snapshot.data} />
            <div className='grid min-w-0 grid-cols-1 gap-4 sm:gap-5 xl:grid-cols-[minmax(360px,1fr)_minmax(460px,1.65fr)]'>
              <ActiveRequests
                rows={snapshot.data?.active}
                summary={snapshot.data?.activeSummary}
                page={
                  snapshot.data
                    ? snapshot.data.activeSummary.page - 1
                    : activePage
                }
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
              refetchInterval={liveMs}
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

function LoadError({ message, retry }: { message: string; retry: () => void }) {
  return <RequestErrorToast message={message} retry={retry} />
}
