import { useTranslation } from 'react-i18next'
import type { UsageInsightsOverview } from '@/api/observability'
import { Skeleton } from '@/components/ui/skeleton'
import { TelemetryChart, type ChartPalette } from '@/components/telemetry-chart'
import { formatCompact, formatPercent, sharedLegend, sharedXAxis, sharedYAxis } from './insight-chart-options'
import { InsightPanel, MetricStrip } from './insight-panel'

export function UsageHealthPanel({ overview, overviewLoading }: {
  overview: UsageInsightsOverview | undefined
  overviewLoading: boolean
}) {
  const { t, i18n } = useTranslation()
  const health = overview?.health

  const granularityLabel: Record<string, string> = {
    '15m': t('usage.insights.quarterHour'),
    '1h': t('usage.insights.hourly'),
    '1d': t('usage.insights.daily'),
    hour: t('usage.insights.hourly'),
    day: t('usage.insights.daily'),
  }
  const healthSubtitle =
    overview?.granularity && granularityLabel[overview.granularity]
      ? `${t('usage.insights.healthDescription')} · ${granularityLabel[overview.granularity]}`
      : t('usage.insights.healthDescription')

  const healthPoints = health?.points ?? []
  const hasHealthData = healthPoints.some((p) => p.totalRequests > 0)

  const healthOption = (palette: ChartPalette) => {
    const series = [
      {
        id: 'health-success',
        name: t('usage.success'),
        type: 'bar' as const,
        stack: 'outcome',
        barMaxWidth: 22,
        itemStyle: { color: '#10b981', borderRadius: [0, 0, 0, 0] },
        data: healthPoints.map((p) => p.successRequests),
      },
      {
        id: 'health-failed',
        name: t('adminObservability.failedRequests'),
        type: 'bar' as const,
        stack: 'outcome',
        barMaxWidth: 22,
        itemStyle: { color: '#ef4444' },
        data: healthPoints.map((p) => p.failedRequests),
      },
      {
        id: 'health-cancelled',
        name: t('usage.cancelled'),
        type: 'bar' as const,
        stack: 'outcome',
        barMaxWidth: 22,
        itemStyle: { color: '#3b82f6' },
        data: healthPoints.map((p) => p.cancelledRequests),
      },
      {
        id: 'health-caller',
        name: t('usage.callerError'),
        type: 'bar' as const,
        stack: 'outcome',
        barMaxWidth: 22,
        itemStyle: { color: '#f59e0b' },
        data: healthPoints.map((p) => p.callerErrorRequests),
      },
    ]
    return {
      tooltip: {
        trigger: 'axis' as const,
        axisPointer: { type: 'shadow' as const },
        backgroundColor: palette.surface,
        borderColor: palette.grid,
        textStyle: { color: palette.text, fontSize: 11 },
      },
      legend: sharedLegend(
        palette,
        series.map((s) => s.name)
      ),
      grid: { left: 4, right: 16, top: 52, bottom: 2, containLabel: true },
      xAxis: sharedXAxis(
        healthPoints.map((p) => p.label),
        palette
      ),
      yAxis: sharedYAxis(palette, (v) => formatCompact(v, i18n.language), {
        minInterval: 1,
      }),
      series,
    }
  }

  return (
    <InsightPanel
      title={t('usage.insights.health')}
      description={healthSubtitle}
    >
      {hasHealthData && health && (
        <MetricStrip
          cols={4}
          items={[
            {
              label: t('usage.insights.successRate'),
              value: formatPercent(health.successRate),
              tone: 'text-emerald-600 dark:text-emerald-400',
            },
            {
              label: t('usage.insights.completionRate'),
              value: formatPercent(health.completionRate),
            },
            {
              label: t('usage.cancelled'),
              value: formatCompact(health.cancelledRequests, i18n.language),
              tone: 'text-blue-600 dark:text-blue-400',
            },
            {
              label: t('usage.serviceFailure'),
              value: formatCompact(health.failedRequests, i18n.language),
              tone:
                health.failedRequests > 0
                  ? 'text-destructive'
                  : 'text-muted-foreground',
            },
          ]}
        />
      )}
      <div className='relative min-h-[200px] flex-1'>
        {hasHealthData ? (
          <TelemetryChart
            option={healthOption}
            label={t('usage.insights.health')}
            className='h-full min-h-0'
          />
        ) : (
          <div className='flex h-full items-center justify-center text-xs text-muted-foreground'>
            {overviewLoading ? (
              <Skeleton role='status' aria-label={t('common.loading')} className='absolute inset-0' />
            ) : t('usage.empty')}
          </div>
        )}
      </div>
    </InsightPanel>
  )
}
