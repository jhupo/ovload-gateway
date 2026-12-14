import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { UsageInsightsOverview } from '@/api/observability'
import { Skeleton } from '@/components/ui/skeleton'
import { TelemetryChart, telemetryLine, type ChartPalette } from '@/components/telemetry-chart'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { formatUsd } from '@/lib/usd'
import { formatPercent, sharedLegend, sharedXAxis, sharedYAxis } from './insight-chart-options'
import { InsightPanel, MetricStrip } from './insight-panel'

type CostMetric = 'cost' | 'savings' | 'cache'

function formatUsdAxis(value: number) {
  if (!Number.isFinite(value)) return '$0.00'
  const amount = Math.abs(value)
  const sign = value < 0 ? '-' : ''
  if (amount >= 1_000) return `${sign}$${(amount / 1_000).toFixed(1)}K`
  return sign + formatUsd(amount.toFixed(10), 'en-US')
}

function parseCostNum(value: string | null | undefined) {
  if (!value) return null
  const n = Number(value)
  return Number.isFinite(n) ? n : null
}

export function UsageCostPanel({ cost, successRequests, overviewLoading }: {
  cost: UsageInsightsOverview['cost'] | undefined
  successRequests: number
  overviewLoading: boolean
}) {
  const { t, i18n } = useTranslation()
  const [costMetric, setCostMetric] = useState<CostMetric>('cost')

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
        telemetryLine('cost-actual', t('usage.insights.estimated'), actual, '#10b981', { area: true }),
      ]
      if (noCache.some((v) => v != null)) {
        list.push(
          telemetryLine('cost-nocache', t('usage.insights.withoutCache'), noCache, '#94a3b8', {
            dashed: true,
          })
        )
      }
      return list
    }
    if (costMetric === 'savings') {
      return [
        telemetryLine(
          'cost-savings',
          t('usage.insights.cacheSavings'),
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
      telemetryLine(
        'cost-cache-token',
        t('usage.insights.tokenCache'),
        costPoints.map((p) =>
          p.totalTokens > 0 ? Number((p.cachedTokenRate * 100).toFixed(1)) : null
        ),
        '#3b82f6',
        { area: true }
      ),
      telemetryLine(
        'cost-cache-req',
        t('usage.insights.requestHits'),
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
    grid: { left: 4, right: 16, top: 52, bottom: 2, containLabel: true },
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
    const ok = successRequests
    if (est == null || ok <= 0) return '—'
    return formatUsd((est / ok).toFixed(8), i18n.language)
  })()

  return (
    <InsightPanel
      title={t('usage.insights.cost')}
      description={t('usage.insights.costDescription')}
      actions={(
        <Tabs className='min-w-0 max-w-full'
          value={costMetric}
          onValueChange={(v) => setCostMetric(v as CostMetric)}
        >
          <TabsList className='max-w-full flex-wrap justify-start'>
            <TabsTrigger value='cost' className='min-h-10 px-2 text-xs sm:min-h-8'>
              {t('usage.insights.costColumn')}
            </TabsTrigger>
            <TabsTrigger value='savings' className='min-h-10 px-2 text-xs sm:min-h-8'>
              {t('usage.insights.savings')}
            </TabsTrigger>
            <TabsTrigger value='cache' className='min-h-10 px-2 text-xs sm:min-h-8'>
              {t('usage.insights.cacheRate')}
            </TabsTrigger>
          </TabsList>
        </Tabs>
      )}
    >
      {hasCostData && cost && (
        <MetricStrip
          cols={4}
          items={[
            {
              label: t('usage.insights.estimated'),
              value: cost.estimatedCost
                ? formatUsd(cost.estimatedCost, i18n.language)
                : '$0.00',
            },
            {
              label: t('usage.insights.cacheSavings'),
              value: cost.cacheSavings
                ? formatUsd(cost.cacheSavings, i18n.language)
                : '$0.00',
              tone: 'text-emerald-600 dark:text-emerald-400',
            },
            {
              label: t('usage.insights.perSuccess'),
              value: costPerSuccess,
            },
            {
              label: t('usage.insights.tokenCache'),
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
            label={t('usage.insights.cost')}
            className='h-full min-h-0'
          />
        ) : (
          <div className='flex h-full items-center justify-center text-xs text-muted-foreground'>
            {overviewLoading ? (
              <Skeleton role='status' aria-label={t('common.loading')} className='absolute inset-0' />
            ) : t('usage.insights.noCost')}
          </div>
        )}
      </div>
    </InsightPanel>
  )
}
