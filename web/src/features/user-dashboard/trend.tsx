import { useState } from 'react'
import { RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type {
  CustomerUsageDay,
  CustomerUsageFilter,
  CustomerUsageSummary,
} from '@/api/customer-usage'
import { Skeleton } from '@/components/ui/skeleton'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { TelemetryChart, telemetryLine } from '@/components/telemetry-chart'
import { usageTrendBuckets } from '@/features/user-usage/trend-buckets'

const periods = ['today', '7d', '30d'] as const
export type Period = (typeof periods)[number]

const chartHeight =
  'h-40 sm:h-60 lg:h-[clamp(7rem,calc(100svh-46rem),15rem)] lg:[@media(max-height:54rem)]:h-26'

type Series = {
  name: string
  color: number
  value: (row?: CustomerUsageSummary) => number | null
}
const countErrors = (row?: CustomerUsageSummary) =>
  row ? row.failed + row.incomplete : 0
const metrics = [
  {
    name: 'requests',
    series: [
      { name: 'requests', color: 0, value: (row) => row?.requests ?? 0 },
      { name: 'succeeded', color: 2, value: (row) => row?.succeeded ?? 0 },
      { name: 'errors', color: 5, value: countErrors },
    ],
  },
  {
    name: 'tokens',
    series: [
      { name: 'totalTokens', color: 4, value: (row) => (row ? row.total_tokens : 0) },
      { name: 'input', color: 0, value: (row) => (row ? row.input_tokens : 0) },
      { name: 'output', color: 1, value: (row) => (row ? row.output_tokens : 0) },
    ],
  },
  {
    name: 'errorRate',
    series: [
      {
        name: 'errorRate',
        color: 5,
        value: (row) => {
          const completed = row ? row.requests - row.running : 0
          return completed ? (countErrors(row) / completed) * 100 : null
        },
      },
    ],
  },
  {
    name: 'latency',
    series: [{ name: 'latency', color: 4, value: (row) => row?.avg_latency_ms ?? null }],
  },
] satisfies { name: string; series: Series[] }[]

export function DashboardTrend({
  data,
  period,
  filter,
  timeZone,
  loading,
  busy,
  refresh,
  onPeriodChange,
}: {
  data?: CustomerUsageDay[]
  period: Period
  filter: CustomerUsageFilter
  timeZone: string
  loading: boolean
  busy: boolean
  refresh: () => void
  onPeriodChange: (period: Period) => void
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t('liveDashboard.' + key)
  const [{ name, series }, setMetric] = useState(metrics[0])
  const hourly = period === 'today'
  const { stamps, rows } = usageTrendBuckets({
    items: data ?? [],
    filter,
    hourly,
    timeZone,
  })
  const date = new Intl.DateTimeFormat(
    i18n.language,
    hourly
      ? { timeZone, hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }
      : { timeZone: 'UTC', month: 'short', day: 'numeric' }
  )
  const number = new Intl.NumberFormat(i18n.language, {
    notation: 'compact',
    maximumFractionDigits: 2,
  })

  const points = series.map((line) =>
    stamps.map((stamp) => line.value(rows.get(stamp)))
  )
  const showZeroLine =
    !data?.length ||
    points.every((line) => line.every((value) => value == null))
  const format = (value: number) =>
    number.format(value) +
    (name === 'errorRate' ? '%' : name === 'latency' ? ' ms' : '')

  return (
    <section className='min-w-0' aria-labelledby='customer-trend-title'>
      <Card className='h-full gap-2 p-3 shadow-none sm:p-4 lg:gap-2 lg:[@media(max-height:54rem)]:p-3'>
        <div className='flex flex-wrap items-center justify-between gap-2'>
          <h2 id='customer-trend-title' className='text-base font-semibold'>
            {tr('trend')}
          </h2>
          <div className='flex items-center gap-2'>
            <Select
              value={period}
              onValueChange={(value) => {
                const next = periods.find((item) => item === value)
                if (next) onPeriodChange(next)
              }}
            >
              <SelectTrigger className='h-8' aria-label={tr('range')}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {periods.map((value) => (
                  <SelectItem key={value} value={value}>
                    {tr(value)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              variant='outline'
              size='icon-sm'
              aria-label={tr('refresh')}
              title={tr('refresh')}
              onClick={refresh}
              disabled={busy}
            >
              <RefreshCw aria-hidden='true' className='size-4' />
            </Button>
          </div>
        </div>
        <Tabs
          value={name}
          onValueChange={(value) => {
            const metric = metrics.find((item) => item.name === value)
            if (metric) setMetric(metric)
          }}
        >
          <TabsList aria-label={tr('trend')} className='mx-auto max-w-full flex-wrap max-[380px]:grid max-[380px]:w-full max-[380px]:grid-cols-2'>
            {metrics.map(({ name }) => (
              <TabsTrigger
                key={name}
                value={name}
                className='min-h-10 px-1 text-xs sm:min-h-8 sm:px-3'
              >
                {tr(name)}
              </TabsTrigger>
            ))}
          </TabsList>
          <TabsContent value={name}>
            {loading ? (
              <Skeleton role='status' aria-label={tr('loading')} className={chartHeight} />
            ) : (
              <>
                <TelemetryChart
                  label={tr(name)}
                  className={chartHeight}
                  option={(palette) => ({
                    grid: {
                      left: 8,
                      right: 10,
                      bottom: 4,
                      top: series.length > 1 ? 34 : 10,
                      containLabel: true,
                    },
                    legend: {
                      show: !showZeroLine && series.length > 1,
                      top: 0,
                      itemWidth: 10,
                      itemHeight: 8,
                      itemGap: 8,
                      textStyle: { color: palette.text, fontSize: 11 },
                    },
                    tooltip: {
                      show: !showZeroLine,
                      trigger: 'axis',
                      confine: true,
                      renderMode: 'richText',
                      backgroundColor: palette.surface,
                      borderColor: palette.grid,
                      textStyle: { color: palette.text },
                      valueFormatter: (value: unknown) =>
                        typeof value === 'number' ? format(value) : '—',
                    },
                    xAxis: {
                      type: 'category',
                      boundaryGap: false,
                      data: stamps.map((stamp) => date.format(stamp)),
                      axisLine: { show: false },
                      axisTick: { show: false },
                      axisLabel: { color: palette.text, fontSize: 10, hideOverlap: true },
                    },
                    yAxis: {
                      type: 'value',
                      min: 0,
                      splitNumber: 3,
                      minInterval: name === 'requests' || name === 'tokens' ? 1 : 0,
                      axisLabel: { color: palette.text, fontSize: 10, hideOverlap: true, formatter: format },
                      splitLine: {
                        lineStyle: { color: palette.grid },
                      },
                    },
                    series: series.map((line, index) => ({
                      ...telemetryLine(
                        line.name, tr(line.name), showZeroLine ? [] : points[index],
                        palette.colors[line.color],
                        { area: index === 0 }
                      ),
                      markLine: showZeroLine && index === 0 ? {
                        animation: false,
                        silent: true,
                        symbol: 'none',
                        label: { show: false },
                        lineStyle: {
                          color: palette.colors[line.color],
                          type: 'dashed',
                          width: 2,
                        },
                        data: [{ yAxis: 0 }],
                      } : { data: [] },
                    })),
                  })}
                />
                <div className='sr-only'>
                  <table>
                    <caption>{tr(name)}</caption>
                    <thead>
                      <tr>
                        <th>{tr('time')}</th>
                        {series.map((line) => (
                          <th key={line.name}>{tr(line.name)}</th>
                        ))}
                      </tr>
                    </thead>
                    <tbody>
                      {stamps.map((stamp, index) => (
                        <tr key={stamp}>
                          <th>{date.format(stamp)}</th>
                          {series.map((line, lineIndex) => {
                            const value = points[lineIndex][index]
                            return (
                              <td key={line.name}>
                                {value == null ? '—' : format(value)}
                              </td>
                            )
                          })}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </>
            )}
          </TabsContent>
        </Tabs>
      </Card>
    </section>
  )
}
