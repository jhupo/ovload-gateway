import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { UsageInsightsOverview } from '@/api/observability'
import { Skeleton } from '@/components/ui/skeleton'
import { TelemetryChart, telemetryLine, type ChartPalette } from '@/components/telemetry-chart'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { formatDurationMs, sharedLegend, sharedXAxis, sharedYAxis } from './insight-chart-options'
import { InsightPanel, MetricStrip } from './insight-panel'

type PerfMetric = 'ttft' | 'latency' | 'wait' | 'throughput'

function formatDurationAxis(value: number) {
  if (!Number.isFinite(value)) return '—'
  if (value < 1_000) return `${Math.round(value)} ms`
  return `${(value / 1_000).toFixed(value >= 10_000 ? 0 : 1)} s`
}

export function UsagePerformancePanel({ perf, overviewLoading }: {
  perf: UsageInsightsOverview['performance'] | undefined
  overviewLoading: boolean
}) {
  const { t, i18n } = useTranslation()
  const [perfMetric, setPerfMetric] = useState<PerfMetric>('ttft')

  const perfPoints = perf?.points ?? []
  const perfSeriesData = (() => {
    if (perfMetric === 'ttft') {
      return [
        telemetryLine(
          'perf-ttft-p50',
          'P50',
          perfPoints.map((p) => p.firstTokenP50Ms),
          '#3b82f6',
          { area: true }
        ),
        telemetryLine(
          'perf-ttft-p95',
          'P95',
          perfPoints.map((p) => p.firstTokenP95Ms),
          '#f59e0b'
        ),
      ]
    }
    if (perfMetric === 'latency') {
      return [
        telemetryLine(
          'perf-lat-p50',
          'P50',
          perfPoints.map((p) => p.latencyP50Ms),
          '#3b82f6',
          { area: true }
        ),
        telemetryLine(
          'perf-lat-p95',
          'P95',
          perfPoints.map((p) => p.latencyP95Ms),
          '#f59e0b'
        ),
      ]
    }
    if (perfMetric === 'wait') {
      return [
        telemetryLine(
          'perf-wait-sel',
          t('usage.insights.selection'),
          perfPoints.map((p) => p.accountSelectionWaitP95Ms),
          '#3b82f6',
          { area: true }
        ),
        telemetryLine(
          'perf-wait-adm',
          t('usage.insights.admission'),
          perfPoints.map((p) => p.admissionDecisionP95Ms),
          '#10b981'
        ),
      ]
    }
    return [
      telemetryLine(
        'perf-tps-p50',
        'P50',
        perfPoints.map((p) => p.outputThroughputP50),
        '#10b981',
        { area: true }
      ),
      telemetryLine(
        'perf-tps-p90',
        'P90',
        perfPoints.map((p) => p.outputThroughputP90),
        '#3b82f6'
      ),
    ]
  })()
  const hasPerfData = perfSeriesData.some((s) =>
    s.data.some((v) => v != null)
  )

  const perfOption = (palette: ChartPalette) => ({
    tooltip: {
      trigger: 'axis' as const,
      backgroundColor: palette.surface,
      borderColor: palette.grid,
      textStyle: { color: palette.text, fontSize: 11 },
    },
    legend: sharedLegend(
      palette,
      perfSeriesData.map((s) => s.name)
    ),
    grid: { left: 4, right: 16, top: 52, bottom: 2, containLabel: true },
    xAxis: sharedXAxis(
      perfPoints.map((p) => p.label),
      palette
    ),
    yAxis: sharedYAxis(
      palette,
      perfMetric === 'throughput'
        ? (v) => `${Math.round(v)} t/s`
        : formatDurationAxis
    ),
    series: perfSeriesData,
  })

  const perfSummaryItems =
    perfMetric === 'ttft'
      ? [
          {
            label: 'TTFT P50',
            value: formatDurationMs(perf?.firstTokenP50Ms, i18n.language),
            tone: 'text-blue-600 dark:text-blue-400',
          },
          {
            label: 'TTFT P95',
            value: formatDurationMs(perf?.firstTokenP95Ms, i18n.language),
            tone: 'text-amber-600 dark:text-amber-400',
          },
          {
            label: t('usage.insights.latencyP50'),
            value: formatDurationMs(perf?.latencyP50Ms, i18n.language),
          },
        ]
      : perfMetric === 'latency'
        ? [
            {
              label: t('usage.insights.latencyP50'),
              value: formatDurationMs(perf?.latencyP50Ms, i18n.language),
              tone: 'text-blue-600 dark:text-blue-400',
            },
            {
              label: t('usage.insights.latencyP95'),
              value: formatDurationMs(perf?.latencyP95Ms, i18n.language),
              tone: 'text-amber-600 dark:text-amber-400',
            },
            {
              label: 'TTFT P95',
              value: formatDurationMs(perf?.firstTokenP95Ms, i18n.language),
            },
          ]
        : perfMetric === 'wait'
          ? [
              {
                label: t('usage.insights.selectionWait'),
                value: formatDurationMs(
                  perf?.accountSelectionWaitP95Ms,
                  i18n.language
                ),
                tone: 'text-blue-600 dark:text-blue-400',
              },
              {
                label: t('usage.insights.admissionDecision'),
                value: formatDurationMs(
                  perf?.admissionDecisionP95Ms,
                  i18n.language
                ),
                tone: 'text-emerald-600 dark:text-emerald-400',
              },
              {
                label: t('usage.insights.latencyP95'),
                value: formatDurationMs(perf?.latencyP95Ms, i18n.language),
              },
            ]
          : [
              {
                label: t('usage.insights.speedP50'),
                value:
                  perf?.outputThroughputP50 != null
                    ? `${perf.outputThroughputP50} t/s`
                    : '—',
                tone: 'text-emerald-600 dark:text-emerald-400',
              },
              {
                label: t('usage.insights.speedP90'),
                value:
                  perf?.outputThroughputP90 != null
                    ? `${perf.outputThroughputP90} t/s`
                    : '—',
                tone: 'text-blue-600 dark:text-blue-400',
              },
              {
                label: 'TTFT P50',
                value: formatDurationMs(perf?.firstTokenP50Ms, i18n.language),
              },
            ]

  return (
    <InsightPanel
      title={t('usage.insights.performance')}
      description={t('usage.insights.performanceDescription')}
      actions={(
        <Tabs className='min-w-0 max-w-full'
          value={perfMetric}
          onValueChange={(v) => setPerfMetric(v as PerfMetric)}
        >
          <TabsList className='max-w-full flex-wrap justify-start'>
            <TabsTrigger value='ttft' className='min-h-10 px-2 text-xs sm:min-h-8'>
              TTFT
            </TabsTrigger>
            <TabsTrigger value='latency' className='min-h-10 px-2 text-xs sm:min-h-8'>
              {t('usage.duration')}
            </TabsTrigger>
            <TabsTrigger value='wait' className='min-h-10 px-2 text-xs sm:min-h-8'>
              {t('usage.insights.wait')}
            </TabsTrigger>
            <TabsTrigger value='throughput' className='min-h-10 px-2 text-xs sm:min-h-8'>
              {t('usage.insights.rate')}
            </TabsTrigger>
          </TabsList>
        </Tabs>
      )}
    >
      {hasPerfData && (
        <MetricStrip cols={3} stripKey={perfMetric} items={perfSummaryItems} />
      )}
      <div className='relative min-h-[200px] flex-1'>
        {hasPerfData ? (
          <TelemetryChart
            key={perfMetric}
            option={perfOption}
            label={t('usage.insights.performance')}
            className='h-full min-h-0'
          />
        ) : (
          <div className='flex h-full items-center justify-center text-xs text-muted-foreground'>
            {overviewLoading ? (
              <Skeleton role='status' aria-label={t('common.loading')} className='absolute inset-0' />
            ) : t('usage.insights.noSamples')}
          </div>
        )}
      </div>
    </InsightPanel>
  )
}
