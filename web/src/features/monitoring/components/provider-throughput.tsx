import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { MonitoringSnapshot } from '@/api/monitoring'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { TelemetryChart, type ChartPalette } from '@/components/telemetry-chart'

export function ProviderThroughput({ data }: { data?: MonitoringSnapshot }) {
  const { t, i18n } = useTranslation()
  const timeZone = useSiteTimezone()
  const [mode, setMode] = useState<'throughput' | 'latency'>('throughput')
  const points = data?.points ?? []
  const qps = points.map((point) => point.requests / point.seconds)
  const tps = points.map((point) =>
    point.tokens === null ? null : point.tokens / point.seconds / 1000
  )
  const latencyMs = points.map((point) => point.latencyMs)
  const firstTokenMs = points.map((point) => point.firstTokenMs)
  const failed = points.map((point) => point.failed)
  const labels = points.map((point) =>
    new Date(point.bucket).toLocaleString(i18n.language, {
      timeZone,
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    })
  )
  const number = (value: number | null | undefined) =>
    value == null
      ? '-'
      : new Intl.NumberFormat(i18n.language, {
          maximumFractionDigits: 2,
        }).format(value)
  const tpsUnit = t('monitoring.throughput.tpsUnit')
  const latencyLabel = t('usage.averageDuration')
  const ttftLabel = t('usage.firstToken')
  const failedLabel = t('adminObservability.failedRequests')

  const trend = (palette: ChartPalette) =>
    mode === 'throughput'
      ? {
          color: [palette.colors[0], palette.colors[2]],
          grid: { left: 8, right: 16, top: 24, bottom: 6, containLabel: true },
          tooltip: {
            trigger: 'axis',
            backgroundColor: palette.surface,
            borderColor: palette.grid,
            textStyle: { color: palette.text, fontSize: 11 },
          },
          xAxis: {
            type: 'category',
            boundaryGap: false,
            data: labels,
            axisLine: { lineStyle: { color: palette.grid } },
            axisTick: { show: false },
            axisLabel: { color: palette.text, fontSize: 9, hideOverlap: true },
          },
          yAxis: [
            {
              type: 'value',
              name: 'QPS',
              nameTextStyle: { color: palette.text, fontSize: 9, align: 'left' },
              axisLabel: { color: palette.text, fontSize: 9 },
              splitLine: {
                lineStyle: { color: palette.grid, type: 'dashed' },
              },
            },
            {
              type: 'value',
              name: tpsUnit,
              nameTextStyle: {
                color: palette.text,
                fontSize: 9,
                align: 'right',
              },
              axisLabel: { color: palette.text, fontSize: 9 },
              splitLine: { show: false },
            },
          ],
          series: [
            {
              id: 'provider-qps',
              name: 'QPS',
              type: 'line',
              data: qps,
              smooth: 0.38,
              areaStyle: { color: palette.colors[0], opacity: 0.06 },
              showSymbol: false,
              lineStyle: { width: 2, color: palette.colors[0] },
            },
            {
              id: 'provider-tps',
              name: tpsUnit,
              type: 'line',
              yAxisIndex: 1,
              data: tps,
              smooth: 0.38,
              showSymbol: false,
              lineStyle: { width: 2, color: palette.colors[2] },
            },
          ],
        }
      : {
          color: [palette.colors[0], palette.colors[1], '#ef4444'],
          grid: { left: 8, right: 16, top: 24, bottom: 6, containLabel: true },
          tooltip: {
            trigger: 'axis',
            backgroundColor: palette.surface,
            borderColor: palette.grid,
            textStyle: { color: palette.text, fontSize: 11 },
          },
          xAxis: {
            type: 'category',
            boundaryGap: true,
            data: labels,
            axisLine: { lineStyle: { color: palette.grid } },
            axisTick: { show: false },
            axisLabel: { color: palette.text, fontSize: 9, hideOverlap: true },
          },
          yAxis: [
            {
              type: 'value',
              name: 'ms',
              nameTextStyle: { color: palette.text, fontSize: 9, align: 'left' },
              axisLabel: { color: palette.text, fontSize: 9 },
              splitLine: {
                lineStyle: { color: palette.grid, type: 'dashed' },
              },
            },
            {
              type: 'value',
              name: failedLabel,
              minInterval: 1,
              nameTextStyle: {
                color: palette.text,
                fontSize: 9,
                align: 'right',
              },
              axisLabel: { color: palette.text, fontSize: 9 },
              splitLine: { show: false },
            },
          ],
          series: [
            {
              id: 'provider-latency',
              name: latencyLabel,
              type: 'line',
              data: latencyMs,
              smooth: 0.35,
              connectNulls: true,
              showSymbol: false,
              lineStyle: { width: 2, color: palette.colors[0] },
            },
            {
              id: 'provider-ttft',
              name: ttftLabel,
              type: 'line',
              data: firstTokenMs,
              smooth: 0.35,
              connectNulls: true,
              showSymbol: false,
              lineStyle: { width: 2, color: palette.colors[1] },
            },
            {
              id: 'provider-failed',
              name: failedLabel,
              type: 'bar',
              yAxisIndex: 1,
              barMaxWidth: 12,
              itemStyle: { color: '#ef4444', opacity: 0.55, borderRadius: [3, 3, 0, 0] },
              data: failed,
            },
          ],
        }

  const latestLatency = [...latencyMs].reverse().find((v) => v != null) ?? null
  const latestTtft = [...firstTokenMs].reverse().find((v) => v != null) ?? null

  return (
    // ai-design-check-ignore-next-line use-shared-looks -- Preserve the established telemetry panel and its bounded scrolling layout.
    <section
      data-testid='provider-throughput'
      aria-labelledby='provider-throughput-title'
      className='flex min-h-[300px] min-w-0 flex-col overflow-hidden rounded-xl border border-border/70 bg-card shadow-xs xl:h-[312px]'
    >
      <div className='flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-1.5 border-b px-4 py-2 sm:px-5'>
        <div className='min-w-0'>
          {/* ai-design-check-ignore-next-line use-shared-looks -- Existing section heading; the project has no shared Heading component. */}
          <h2
            id='provider-throughput-title'
            className='truncate text-sm font-semibold'
          >
            {t('monitoring.throughput.title')}
          </h2>
          <div className='mt-0.5 flex items-center gap-3 text-xs text-muted-foreground tabular-nums'>
            {mode === 'throughput' ? (
              <>
                <span>
                  <strong className='font-semibold text-foreground'>
                    {number(qps.at(-1))}
                  </strong>{' '}
                  QPS
                </span>
                <span>
                  <strong className='font-semibold text-foreground'>
                    {number(tps.at(-1))}
                  </strong>{' '}
                  {tpsUnit}
                </span>
              </>
            ) : (
              <>
                <span>
                  {ttftLabel}:{' '}
                  <strong className='font-semibold text-foreground'>
                    {latestTtft == null ? '-' : `${number(latestTtft)} ms`}
                  </strong>
                </span>
                <span>
                  {latencyLabel}:{' '}
                  <strong className='font-semibold text-foreground'>
                    {latestLatency == null ? '-' : `${number(latestLatency)} ms`}
                  </strong>
                </span>
              </>
            )}
          </div>
        </div>
        <Tabs
          value={mode}
          onValueChange={(v) => setMode(v as 'throughput' | 'latency')}
        >
          <TabsList className='h-7'>
            <TabsTrigger value='throughput' className='px-2.5 text-xs'>
              QPS / TPS
            </TabsTrigger>
            <TabsTrigger value='latency' className='px-2.5 text-xs'>
              {t('usage.latency')} / {t('monitoring.requests.requestErrorsShort')}
            </TabsTrigger>
          </TabsList>
        </Tabs>
      </div>
      <div className='relative flex min-h-[190px] flex-1 items-stretch p-3 sm:p-4'>
        <TelemetryChart
          key={mode}
          option={trend}
          label={t('monitoring.throughput.chartLabel')}
          className='h-full min-h-0'
          updateDuration={650}
        />
        <div className='pointer-events-none absolute inset-0 flex items-center justify-center'>
          {!points.length && (
            <span className='text-sm text-muted-foreground'>
              {t('data_table.no_results')}
            </span>
          )}
        </div>
      </div>
    </section>
  )
}
