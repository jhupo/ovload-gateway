import { useQuery } from '@tanstack/react-query'
import { motion } from 'motion/react'
import { useTranslation } from 'react-i18next'
import { loadMonitoring } from '@/api/monitoring'
import { observability } from '@/api/observability'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { ConfigurationSection } from '@/components/configuration-section'
import { type StatusGroup, type StatusWindow } from './data'
import { HealthBadge } from './health'

export type StatusHistoryBucket = {
  status: 'healthy' | 'degraded' | 'down' | 'empty'
  label: string
}

const windowSeconds: Record<StatusWindow, number> = {
  '90m': 90 * 60,
  '24h': 24 * 3600,
  '7d': 7 * 86400,
  '30d': 30 * 86400,
}

export function StatusCard({
  group,
  window,
  index = 0,
}: {
  group: StatusGroup
  window: StatusWindow
  index?: number
}) {
  const { t, i18n } = useTranslation()
  const session = useIdentitySession((s) => s.session)
  useIdentitySession((s) => s.grants)
  const canReadMetrics =
    session?.audience === 'management' && allows('usage.read')

  const telemetry = useQuery({
    queryKey: ['channel-status-telemetry', session?.id, group.id, window],
    queryFn: async ({ signal }) => {
      const now = Date.now()
      const from = new Date(now - windowSeconds[window] * 1000).toISOString()
      const to = new Date(now).toISOString()
      const monParams = new URLSearchParams({
        from,
        to,
        group_id: group.id,
        active_page: '1',
        active_page_size: '1',
      })
      const sumParams = new URLSearchParams({
        startTime: from,
        endTime: to,
        groupId: group.id,
      })
      const [snapshot, summary] = await Promise.all([
        loadMonitoring(monParams, signal),
        observability.summary(sumParams, signal),
      ])
      return { snapshot, summary }
    },
    enabled: canReadMetrics,
    staleTime: 30_000,
    retry: false,
  })

  const points = telemetry.data?.snapshot.points ?? []
  const totalRequests = points.reduce((sum, p) => sum + p.requests, 0)
  const totalSucceeded = points.reduce((sum, p) => sum + p.succeeded, 0)
  const availability =
    totalRequests > 0 ? (totalSucceeded / totalRequests) * 100 : null

  const ttftMeasured = points.filter(
    (p) => p.firstTokenMs !== null && p.firstTokenSamples > 0
  )
  const ttftSamples = ttftMeasured.reduce((s, p) => s + p.firstTokenSamples, 0)
  const avgTtft =
    ttftSamples > 0
      ? ttftMeasured.reduce(
          (s, p) => s + p.firstTokenMs! * p.firstTokenSamples,
          0
        ) / ttftSamples
      : null

  const parseCount = (raw?: string) => {
    if (!raw) return 0
    const n = Number(raw.replace(/,/g, ''))
    return Number.isFinite(n) ? n : 0
  }
  const summary = telemetry.data?.summary
  const inputTokens = parseCount(summary?.inputTokens)
  const cachedInputTokens = parseCount(summary?.cachedInputTokens)
  const cacheRate =
    inputTokens > 0 ? (cachedInputTokens / inputTokens) * 100 : null

  const history: StatusHistoryBucket[] =
    totalRequests > 0
      ? points.map((p) => {
          const status: StatusHistoryBucket['status'] =
            p.requests === 0
              ? 'empty'
              : p.failed === 0
                ? 'healthy'
                : p.succeeded > 0
                  ? 'degraded'
                  : 'down'
          return {
            status,
            label: `${p.bucket}: ${p.succeeded}/${p.requests}`,
          }
        })
      : []

  const health = !group.enabled
    ? 'paused'
    : availability === null
      ? 'insufficient'
      : availability >= 99
        ? 'healthy'
        : availability >= 95
          ? 'warning'
          : 'critical'

  const fmtPct = (v: number | null) =>
    v === null
      ? '-'
      : `${new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 1 }).format(v)}%`
  const fmtMs = (v: number | null) =>
    v === null
      ? '-'
      : v >= 1000
        ? `${new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 }).format(v / 1000)}s`
        : `${Math.round(v)}ms`

  const metricValues: Record<string, string> = {
    cacheRate: fmtPct(cacheRate),
    availability: fmtPct(availability),
    firstToken: fmtMs(avgTtft),
  }

  return (
    <motion.div
      initial={{ opacity: 0, y: 10 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{
        duration: 0.28,
        delay: Math.min(index * 0.04, 0.24),
        ease: [0.22, 1, 0.36, 1],
      }}
      className='h-full'
    >
      <ConfigurationSection
        title={group.name}
        action={<HealthBadge health={health} />}
        className='group h-full transition-all duration-200 hover:-translate-y-0.5 hover:border-primary/35 hover:shadow-md'
      >
        <dl className='grid grid-cols-3 gap-3 px-2 py-1 sm:px-4'>
          {(['cacheRate', 'availability', 'firstToken'] as const).map(
            (key, idx) => (
              <div
                key={key}
                className={cn(
                  'min-w-0',
                  idx === 1 && 'text-center',
                  idx === 2 && 'text-right'
                )}
              >
                <dt className='text-[11px] text-muted-foreground'>
                  {t(`channelStatus.${key}`)}
                </dt>
                <dd className='mt-1.5 text-xl font-semibold tabular-nums transition-colors duration-200 group-hover:text-foreground'>
                  {canReadMetrics && telemetry.isPending ? (
                    <span className='inline-block h-6 w-12 animate-pulse rounded bg-muted align-middle motion-reduce:animate-none' />
                  ) : (
                    metricValues[key]
                  )}
                </dd>
              </div>
            )
          )}
        </dl>
        <div>
          {canReadMetrics && telemetry.isError ? (
            <div
              role='alert'
              className='flex items-center justify-between gap-2 rounded-md border border-destructive/30 bg-destructive/5 px-3 py-2 text-xs text-destructive'
            >
              <span className='truncate'>
                {t('featureAvailability.unavailable')}
              </span>
              <Button
                type='button'
                size='xs'
                variant='outline'
                onClick={() => void telemetry.refetch()}
              >
                {t('common.retry', { defaultValue: '重试' })}
              </Button>
            </div>
          ) : history.length > 0 ? (
            <>
              <div className='mb-2 flex items-center justify-between gap-2 text-[11px] text-muted-foreground'>
                <span>
                  {t('channelStatus.intervals', { count: history.length })}
                </span>
                <span>{t(`channelStatus.windows.${window}`)}</span>
              </div>
              <div
                role='img'
                aria-label={t('channelStatus.intervals', {
                  count: history.length,
                })}
                className='flex h-3.5 items-center gap-1 rounded-xs'
              >
                {history.map((bucket, barIndex) => (
                  <span
                    key={barIndex}
                    title={bucket.label}
                    className={cn(
                      'h-3 min-w-0 flex-1 rounded-xs transition-all duration-150 hover:scale-y-125',
                      bucket.status === 'healthy' && 'bg-emerald-500/80',
                      bucket.status === 'degraded' && 'bg-amber-500/80',
                      bucket.status === 'down' && 'bg-destructive/80',
                      bucket.status === 'empty' && 'bg-muted-foreground/20'
                    )}
                  />
                ))}
              </div>
              <div className='mt-2 flex items-center justify-between text-[10px] text-muted-foreground'>
                <span>{t(`channelStatus.starts.${window}`)}</span>
                <span>{t('channelStatus.now')}</span>
              </div>
            </>
          ) : (
            <div
              role='status'
              className='flex items-center justify-between gap-2 rounded-md border border-dashed border-border/70 bg-muted/20 px-3 py-2.5 text-xs text-muted-foreground'
            >
              <span>{t('channelStatus.noData')}</span>
              <span className='shrink-0 text-[11px]'>
                {t(`channelStatus.windows.${window}`)}
              </span>
            </div>
          )}
        </div>
      </ConfigurationSection>
    </motion.div>
  )
}
