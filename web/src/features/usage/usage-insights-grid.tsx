import { useState } from 'react'
import { CornerDownRight } from 'lucide-react'
import { motion } from 'motion/react'
import { useTranslation } from 'react-i18next'
import type {
  DiagnosticDimension,
  UsageDiagnostics,
  UsageInsightsOverview,
} from '@/api/observability'
import { formatUsd } from '@/lib/usd'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { TelemetryChart, type ChartPalette } from '@/components/telemetry-chart'

type PerfMetric = 'ttft' | 'latency' | 'wait' | 'throughput'
type CostMetric = 'cost' | 'savings' | 'cache'

function formatDurationMs(value: number | null | undefined, locale: string) {
  if (value == null || !Number.isFinite(value)) return '—'
  if (value < 1_000) return `${Math.round(value)} ms`
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }).format(value / 1_000)} s`
}

function formatDurationAxis(value: number) {
  if (!Number.isFinite(value)) return '—'
  if (value < 1_000) return `${Math.round(value)} ms`
  return `${(value / 1_000).toFixed(value >= 10_000 ? 0 : 1)} s`
}

function formatCompact(value: number, locale: string) {
  if (!Number.isFinite(value)) return '0'
  if (Math.abs(value) >= 1_000_000) {
    return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(value / 1_000_000)}M`
  }
  if (Math.abs(value) >= 1_000) {
    return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(value / 1_000)}K`
  }
  return new Intl.NumberFormat(locale).format(Math.round(value))
}

function formatUsdAxis(value: number) {
  if (!Number.isFinite(value) || value === 0) return '$0'
  const abs = Math.abs(value)
  if (abs >= 1_000) return `$${(value / 1_000).toFixed(1)}K`
  if (abs < 0.0001) return `$${value.toFixed(6).replace(/0+$/, '')}`
  if (abs < 0.001) return `$${value.toFixed(5).replace(/0+$/, '')}`
  if (abs < 0.01) return `$${value.toFixed(3)}`
  return `$${value.toFixed(abs < 1 ? 2 : 1)}`
}

function formatPercent(value: number | null | undefined) {
  if (value == null || !Number.isFinite(value)) return '—'
  return `${(value * 100).toFixed(1)}%`
}

function parseCostNum(value: string | null | undefined) {
  if (!value) return null
  const n = Number(value)
  return Number.isFinite(n) ? n : null
}

function lineSeries(
  id: string,
  name: string,
  data: Array<number | null>,
  color: string,
  options: { area?: boolean; dashed?: boolean } = {}
) {
  const sampleCount = data.reduce<number>(
    (count, v) => count + (v == null ? 0 : 1),
    0
  )
  const showSymbol = sampleCount > 0 && sampleCount <= 12
  return {
    id,
    name,
    type: 'line' as const,
    data,
    smooth: 0.35,
    connectNulls: false,
    showSymbol,
    showAllSymbol: showSymbol,
    symbol: 'circle',
    symbolSize: sampleCount === 1 ? 8 : 5,
    itemStyle: { color },
    lineStyle: {
      color,
      width: options.dashed ? 1.6 : 2.2,
      type: options.dashed ? ('dashed' as const) : ('solid' as const),
    },
    areaStyle: options.area
      ? {
          color: {
            type: 'linear' as const,
            x: 0,
            y: 0,
            x2: 0,
            y2: 1,
            colorStops: [
              { offset: 0, color: `${color}30` },
              { offset: 1, color: `${color}05` },
            ],
          },
        }
      : undefined,
  }
}

function sharedLegend(palette: ChartPalette, data: string[]) {
  return {
    top: 0,
    right: 4,
    itemWidth: 8,
    itemHeight: 8,
    icon: 'circle',
    data,
    textStyle: { color: palette.text, fontSize: 11 },
  }
}

function sharedXAxis(labels: string[], palette: ChartPalette) {
  return {
    type: 'category' as const,
    data: labels,
    axisLine: { show: false },
    axisTick: { show: false },
    axisLabel: { color: palette.text, fontSize: 10, hideOverlap: true },
  }
}

function sharedYAxis(
  palette: ChartPalette,
  formatter: (value: number) => string,
  extra: { minInterval?: number; max?: number } = {}
) {
  return {
    type: 'value' as const,
    splitNumber: 3,
    ...extra,
    axisLine: { show: false },
    axisTick: { show: false },
    axisLabel: { color: palette.text, fontSize: 10, formatter },
    splitLine: { lineStyle: { color: palette.grid, width: 1 } },
  }
}

function MetricStrip({
  items,
  cols = 4,
  stripKey,
}: {
  items: { label: string; value: string; tone?: string }[]
  cols?: 3 | 4
  stripKey?: string
}) {
  return (
    <motion.div
      key={stripKey}
      initial={{ opacity: 0, y: 4 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
      className={`grid gap-2 rounded-xl bg-muted/45 px-2 py-2 ${
        cols === 3 ? 'grid-cols-3' : 'grid-cols-2 sm:grid-cols-4'
      }`}
    >
      {items.map((item) => (
        <div key={item.label} className='grid min-w-0 gap-0.5 px-1.5'>
          <span
            className='truncate text-[10px] font-semibold text-muted-foreground'
            title={item.label}
          >
            {item.label}
          </span>
          <strong
            className={`truncate font-mono text-sm font-bold tabular-nums ${
              item.tone ?? 'text-foreground'
            }`}
            title={item.value}
          >
            {item.value}
          </strong>
        </div>
      ))}
    </motion.div>
  )
}

export function UsageInsightsGrid({
  overview,
  overviewLoading,
  diagnostics,
  diagnosticsLoading,
  dimension,
  onDimensionChange,
}: {
  overview: UsageInsightsOverview | undefined
  overviewLoading: boolean
  diagnostics: UsageDiagnostics | undefined
  diagnosticsLoading: boolean
  dimension: DiagnosticDimension
  onDimensionChange: (dimension: DiagnosticDimension) => void
}) {
  const { t, i18n } = useTranslation()
  const [perfMetric, setPerfMetric] = useState<PerfMetric>('ttft')
  const [costMetric, setCostMetric] = useState<CostMetric>('cost')

  const health = overview?.health
  const perf = overview?.performance
  const cost = overview?.cost

  const granularityLabel: Record<string, string> = {
    '15m': '按 15 分钟聚合',
    '1h': '按小时聚合',
    '1d': '按天聚合',
    hour: '按小时聚合',
    day: '按天聚合',
  }
  const healthSubtitle =
    overview?.granularity && granularityLabel[overview.granularity]
      ? `成功、失败、取消与调用方错误分布 · ${granularityLabel[overview.granularity]}`
      : '成功、失败、取消与调用方错误分布'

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
      grid: { left: 4, right: 16, top: 34, bottom: 2, containLabel: true },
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

  const perfPoints = perf?.points ?? []
  const perfSeriesData = (() => {
    if (perfMetric === 'ttft') {
      return [
        lineSeries(
          'perf-ttft-p50',
          'P50',
          perfPoints.map((p) => p.firstTokenP50Ms),
          '#3b82f6',
          { area: true }
        ),
        lineSeries(
          'perf-ttft-p95',
          'P95',
          perfPoints.map((p) => p.firstTokenP95Ms),
          '#f59e0b'
        ),
      ]
    }
    if (perfMetric === 'latency') {
      return [
        lineSeries(
          'perf-lat-p50',
          'P50',
          perfPoints.map((p) => p.latencyP50Ms),
          '#3b82f6',
          { area: true }
        ),
        lineSeries(
          'perf-lat-p95',
          'P95',
          perfPoints.map((p) => p.latencyP95Ms),
          '#f59e0b'
        ),
      ]
    }
    if (perfMetric === 'wait') {
      return [
        lineSeries(
          'perf-wait-sel',
          '选号 P95',
          perfPoints.map((p) => p.accountSelectionWaitP95Ms),
          '#3b82f6',
          { area: true }
        ),
        lineSeries(
          'perf-wait-adm',
          '准入 P95',
          perfPoints.map((p) => p.admissionDecisionP95Ms),
          '#10b981'
        ),
      ]
    }
    return [
      lineSeries(
        'perf-tps-p50',
        'P50',
        perfPoints.map((p) => p.outputThroughputP50),
        '#10b981',
        { area: true }
      ),
      lineSeries(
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
    grid: { left: 4, right: 16, top: 34, bottom: 2, containLabel: true },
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
            label: '总耗时 P50',
            value: formatDurationMs(perf?.latencyP50Ms, i18n.language),
          },
        ]
      : perfMetric === 'latency'
        ? [
            {
              label: '总耗时 P50',
              value: formatDurationMs(perf?.latencyP50Ms, i18n.language),
              tone: 'text-blue-600 dark:text-blue-400',
            },
            {
              label: '总耗时 P95',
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
                label: '选号等待 P95',
                value: formatDurationMs(
                  perf?.accountSelectionWaitP95Ms,
                  i18n.language
                ),
                tone: 'text-blue-600 dark:text-blue-400',
              },
              {
                label: '准入决策 P95',
                value: formatDurationMs(
                  perf?.admissionDecisionP95Ms,
                  i18n.language
                ),
                tone: 'text-emerald-600 dark:text-emerald-400',
              },
              {
                label: '总耗时 P95',
                value: formatDurationMs(perf?.latencyP95Ms, i18n.language),
              },
            ]
          : [
              {
                label: '输出速率 P50',
                value:
                  perf?.outputThroughputP50 != null
                    ? `${perf.outputThroughputP50} t/s`
                    : '—',
                tone: 'text-emerald-600 dark:text-emerald-400',
              },
              {
                label: '输出速率 P90',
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

  const costPoints = cost?.points ?? []
  const costSeriesData = (() => {
    if (costMetric === 'cost') {
      const actual = costPoints.map((p) =>
        p.totalTokens > 0 || p.estimatedCost != null
          ? parseCostNum(p.estimatedCost)
          : null
      )
      const noCache = costPoints.map((p) =>
        p.totalTokens > 0 || p.noCacheCost != null
          ? parseCostNum(p.noCacheCost)
          : null
      )
      const list = [
        lineSeries('cost-actual', '实际估算', actual, '#10b981', { area: true }),
      ]
      if (noCache.some((v) => v != null)) {
        list.push(
          lineSeries('cost-nocache', '无缓存估算', noCache, '#94a3b8', {
            dashed: true,
          })
        )
      }
      return list
    }
    if (costMetric === 'savings') {
      return [
        lineSeries(
          'cost-savings',
          '缓存节省',
          costPoints.map((p) =>
            p.totalTokens > 0 || p.cacheSavings != null
              ? parseCostNum(p.cacheSavings)
              : null
          ),
          '#10b981',
          { area: true }
        ),
      ]
    }
    return [
      lineSeries(
        'cost-cache-token',
        'Token 缓存率',
        costPoints.map((p) =>
          p.totalTokens > 0 ? Number((p.cachedTokenRate * 100).toFixed(1)) : null
        ),
        '#3b82f6',
        { area: true }
      ),
      lineSeries(
        'cost-cache-req',
        '命中请求率',
        costPoints.map((p) =>
          p.cacheHitRequestRate == null
            ? null
            : Number((p.cacheHitRequestRate * 100).toFixed(1))
        ),
        '#10b981'
      ),
    ]
  })()
  const hasCostData = costSeriesData.some((s) =>
    s.data.some((v) => v != null)
  )

  const costOption = (palette: ChartPalette) => ({
    tooltip: {
      trigger: 'axis' as const,
      backgroundColor: palette.surface,
      borderColor: palette.grid,
      textStyle: { color: palette.text, fontSize: 11 },
    },
    legend: sharedLegend(
      palette,
      costSeriesData.map((s) => s.name)
    ),
    grid: { left: 4, right: 16, top: 34, bottom: 2, containLabel: true },
    xAxis: sharedXAxis(
      costPoints.map((p) => p.label),
      palette
    ),
    yAxis: sharedYAxis(
      palette,
      costMetric === 'cache' ? (v) => `${v}%` : formatUsdAxis,
      costMetric === 'cache' ? { max: 100 } : {}
    ),
    series: costSeriesData,
  })

  const costPerSuccess = (() => {
    const est = parseCostNum(cost?.estimatedCost)
    const ok = health?.successRequests ?? 0
    if (est == null || ok <= 0) return '—'
    return formatUsd((est / ok).toFixed(8), i18n.language)
  })()

  const diagItems = diagnostics?.items ?? []
  const dimensions: { value: DiagnosticDimension; label: string }[] = [
    { value: 'model', label: t('usage.model') },
    { value: 'account', label: t('usage.account') },
    { value: 'apiKey', label: '密钥' },
    { value: 'transport', label: '传输' },
    { value: 'status', label: t('usage.status') },
  ]
  const activeDimLabel =
    dimensions.find((d) => d.value === dimension)?.label ?? t('usage.model')

  return (
    <section
      aria-label='Analytics insights'
      className='grid grid-cols-1 gap-3 xl:grid-cols-2'
    >
      {/* 1. Service Health */}
      <motion.article
        initial={{ opacity: 0, y: 12 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.28, delay: 0.05, ease: [0.22, 1, 0.36, 1] }}
        className='flex min-h-[340px] min-w-0 flex-col gap-3 rounded-xl border border-border/70 bg-card p-4 shadow-xs transition-all duration-200 hover:border-border hover:shadow-md xl:h-[360px]'
      >
        <div className='flex items-start justify-between gap-2'>
          <div className='min-w-0'>
            <h2 className='text-sm font-semibold'>服务健康度</h2>
            <p className='truncate text-xs text-muted-foreground'>
              {healthSubtitle}
            </p>
          </div>
        </div>
        {hasHealthData && health && (
          <MetricStrip
            cols={4}
            items={[
              {
                label: '服务成功率',
                value: formatPercent(health.successRate),
                tone: 'text-emerald-600 dark:text-emerald-400',
              },
              {
                label: '完成率',
                value: formatPercent(health.completionRate),
              },
              {
                label: '已取消',
                value: formatCompact(health.cancelledRequests, i18n.language),
                tone: 'text-blue-600 dark:text-blue-400',
              },
              {
                label: '服务失败',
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
              label='Service health distribution'
              className='h-full min-h-0'
            />
          ) : (
            <div className='flex h-full items-center justify-center text-xs text-muted-foreground'>
              {overviewLoading ? t('adminObservability.loading') : t('usage.empty')}
            </div>
          )}
        </div>
      </motion.article>

      {/* 2. Dimensional Diagnostics */}
      <motion.article
        initial={{ opacity: 0, y: 12 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.28, delay: 0.1, ease: [0.22, 1, 0.36, 1] }}
        className='flex min-h-[340px] min-w-0 flex-col gap-3 overflow-hidden rounded-xl border border-border/70 bg-card p-4 shadow-xs transition-all duration-200 hover:border-border hover:shadow-md xl:h-[360px]'
      >
        <div className='flex flex-wrap items-start justify-between gap-2'>
          <div className='min-w-0'>
            <h2 className='text-sm font-semibold'>维度诊断排行</h2>
            <p className='truncate text-xs text-muted-foreground'>
              按 {activeDimLabel} 聚合请求、错误、延迟与成本
            </p>
          </div>
          <Tabs
            value={dimension}
            onValueChange={(v) => onDimensionChange(v as DiagnosticDimension)}
          >
            <TabsList className='h-7 max-w-full overflow-x-auto no-scrollbar'>
              {dimensions.map((item) => (
                <TabsTrigger
                  key={item.value}
                  value={item.value}
                  className='px-2 text-xs'
                >
                  {item.label}
                </TabsTrigger>
              ))}
            </TabsList>
          </Tabs>
        </div>
        <div className='min-h-0 flex-1 overflow-auto rounded-lg border border-border/60'>
          {diagItems.length > 0 ? (
            <Table>
              <TableHeader className='sticky top-0 z-10 bg-muted/50'>
                <TableRow>
                  <TableHead className='h-8 px-2.5 text-xs'>
                    {activeDimLabel}
                  </TableHead>
                  <TableHead className='h-8 px-2 text-right text-xs'>
                    请求
                  </TableHead>
                  <TableHead className='h-8 px-2 text-center text-xs'>
                    错误
                  </TableHead>
                  <TableHead className='h-8 px-2 text-right text-xs'>
                    性能
                  </TableHead>
                  <TableHead className='h-8 px-2.5 text-right text-xs'>
                    费用
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {diagItems.slice(0, 12).map((item) => {
                  const [primary, secondary] = item.name.includes(' -> ')
                    ? item.name.split(' -> ', 2)
                    : [item.name, null]
                  return (
                    <TableRow key={item.key}>
                      <TableCell className='max-w-44 px-2.5 py-2'>
                        <div className='grid min-w-0 gap-0.5' title={item.name}>
                          <code className='truncate font-mono text-xs font-semibold text-foreground'>
                            {primary}
                          </code>
                          {secondary && (
                            <span className='flex min-w-0 items-center gap-1 text-[11px] text-muted-foreground'>
                              <CornerDownRight className='size-3 shrink-0 text-blue-500' />
                              <code className='truncate font-mono'>
                                {secondary}
                              </code>
                            </span>
                          )}
                        </div>
                      </TableCell>
                      <TableCell className='px-2 py-2 text-right font-mono leading-tight tabular-nums'>
                        <div className='text-xs font-bold text-foreground'>
                          {formatCompact(item.requestCount, i18n.language)}
                        </div>
                        <div className='text-[10px] text-muted-foreground'>
                          {formatPercent(item.requestShare)}
                        </div>
                      </TableCell>
                      <TableCell className='px-2 py-2 text-center font-mono text-xs font-bold tabular-nums'>
                        <span
                          className={
                            item.errorCount > 0
                              ? 'text-destructive'
                              : 'text-muted-foreground/60'
                          }
                        >
                          {item.errorCount}
                        </span>
                      </TableCell>
                      <TableCell className='px-2 py-2 text-right font-mono leading-tight tabular-nums'>
                        <div className='inline-flex items-baseline gap-1 text-xs'>
                          <span className='text-[10px] text-muted-foreground'>
                            TTFT
                          </span>
                          <strong className='font-bold text-blue-600 dark:text-blue-400'>
                            {formatDurationMs(
                              item.firstTokenP95Ms,
                              i18n.language
                            )}
                          </strong>
                        </div>
                        <div className='text-[10px] text-muted-foreground'>
                          P95{' '}
                          {formatDurationMs(item.latencyP95Ms, i18n.language)}
                        </div>
                      </TableCell>
                      <TableCell className='px-2.5 py-2 text-right font-mono text-xs font-bold text-emerald-600 tabular-nums dark:text-emerald-400'>
                        {item.estimatedCost
                          ? formatUsd(item.estimatedCost, i18n.language)
                          : '—'}
                      </TableCell>
                    </TableRow>
                  )
                })}
              </TableBody>
            </Table>
          ) : (
            <div className='flex h-full items-center justify-center text-xs text-muted-foreground'>
              {diagnosticsLoading
                ? t('adminObservability.loading')
                : t('usage.empty')}
            </div>
          )}
        </div>
      </motion.article>

      {/* 3. Performance Trend */}
      <motion.article
        initial={{ opacity: 0, y: 12 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.28, delay: 0.15, ease: [0.22, 1, 0.36, 1] }}
        className='flex min-h-[340px] min-w-0 flex-col gap-3 rounded-xl border border-border/70 bg-card p-4 shadow-xs transition-all duration-200 hover:border-border hover:shadow-md xl:h-[360px]'
      >
        <div className='flex flex-wrap items-start justify-between gap-2'>
          <div className='min-w-0'>
            <h2 className='text-sm font-semibold'>性能与延迟趋势</h2>
            <p className='truncate text-xs text-muted-foreground'>
              首字、总耗时、调度等待与输出速率分位数
            </p>
          </div>
          <Tabs
            value={perfMetric}
            onValueChange={(v) => setPerfMetric(v as PerfMetric)}
          >
            <TabsList className='h-7 max-w-full overflow-x-auto no-scrollbar'>
              <TabsTrigger value='ttft' className='px-2 text-xs'>
                TTFT
              </TabsTrigger>
              <TabsTrigger value='latency' className='px-2 text-xs'>
                总耗时
              </TabsTrigger>
              <TabsTrigger value='wait' className='px-2 text-xs'>
                等待
              </TabsTrigger>
              <TabsTrigger value='throughput' className='px-2 text-xs'>
                速率
              </TabsTrigger>
            </TabsList>
          </Tabs>
        </div>
        {hasPerfData && (
          <MetricStrip cols={3} stripKey={perfMetric} items={perfSummaryItems} />
        )}
        <div className='relative min-h-[200px] flex-1'>
          {hasPerfData ? (
            <TelemetryChart
              key={perfMetric}
              option={perfOption}
              label='Performance trend'
              className='h-full min-h-0'
            />
          ) : (
            <div className='flex h-full items-center justify-center text-xs text-muted-foreground'>
              {overviewLoading ? t('adminObservability.loading') : '暂无该维度采样数据'}
            </div>
          )}
        </div>
      </motion.article>

      {/* 4. Cost & Cache Efficiency */}
      <motion.article
        initial={{ opacity: 0, y: 12 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.28, delay: 0.2, ease: [0.22, 1, 0.36, 1] }}
        className='flex min-h-[340px] min-w-0 flex-col gap-3 rounded-xl border border-border/70 bg-card p-4 shadow-xs transition-all duration-200 hover:border-border hover:shadow-md xl:h-[360px]'
      >
        <div className='flex flex-wrap items-start justify-between gap-2'>
          <div className='min-w-0'>
            <h2 className='text-sm font-semibold'>成本与缓存效率</h2>
            <p className='truncate text-xs text-muted-foreground'>
              上游估算成本、缓存节省与命中率趋势
            </p>
          </div>
          <Tabs
            value={costMetric}
            onValueChange={(v) => setCostMetric(v as CostMetric)}
          >
            <TabsList className='h-7 max-w-full overflow-x-auto no-scrollbar'>
              <TabsTrigger value='cost' className='px-2 text-xs'>
                费用
              </TabsTrigger>
              <TabsTrigger value='savings' className='px-2 text-xs'>
                节省
              </TabsTrigger>
              <TabsTrigger value='cache' className='px-2 text-xs'>
                缓存率
              </TabsTrigger>
            </TabsList>
          </Tabs>
        </div>
        {hasCostData && cost && (
          <MetricStrip
            cols={4}
            items={[
              {
                label: '实际估算',
                value: cost.estimatedCost
                  ? formatUsd(cost.estimatedCost, i18n.language)
                  : '$0.00',
              },
              {
                label: '缓存节省',
                value: cost.cacheSavings
                  ? formatUsd(cost.cacheSavings, i18n.language)
                  : '$0.00',
                tone: 'text-emerald-600 dark:text-emerald-400',
              },
              {
                label: '单次成功成本',
                value: costPerSuccess,
              },
              {
                label: 'Token 缓存率',
                value: formatPercent(cost.cachedTokenRate),
                tone: 'text-blue-600 dark:text-blue-400',
              },
            ]}
          />
        )}
        <div className='relative min-h-[200px] flex-1'>
          {hasCostData ? (
            <TelemetryChart
              key={costMetric}
              option={costOption}
              label='Cost and cache efficiency'
              className='h-full min-h-0'
            />
          ) : (
            <div className='flex h-full items-center justify-center text-xs text-muted-foreground'>
              {overviewLoading ? t('adminObservability.loading') : '暂无成本与缓存数据'}
            </div>
          )}
        </div>
      </motion.article>
    </section>
  )
}
