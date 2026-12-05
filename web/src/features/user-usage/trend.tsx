import { useTranslation } from 'react-i18next'
import type {
  CustomerUsageDay,
  CustomerUsageFilter,
} from '@/api/customer-usage'
import { formatUsd } from '@/lib/usd'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { TelemetryChart } from '@/components/telemetry-chart'

export function UsageTrend({
  items,
  filter,
  hourly,
}: {
  items: CustomerUsageDay[]
  filter: CustomerUsageFilter
  hourly: boolean
}) {
  const { t, i18n } = useTranslation()
  const zone = useSiteTimezone()
  const tr = (key: string) => t('liveUsage.' + key)
  const step = hourly ? 3600000 : 86400000
  const rows = new Map(
    items.map((row) => [Date.parse(row.bucket_start ?? row.date), row.summary])
  )
  const stamps: number[] = []
  for (
    let stamp = Math.floor(Date.parse(filter.from) / step) * step;
    stamp < Date.parse(filter.to);
    stamp += step
  )
    stamps.push(stamp)
  const time = new Intl.DateTimeFormat(i18n.language, {
    timeZone: hourly ? zone : 'UTC',
    month: '2-digit',
    day: '2-digit',
    ...(hourly
      ? { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' as const }
      : {}),
  })
  const series = [
    ['input_tokens', 'input'],
    ['output_tokens', 'output'],
    ['cache_write_input_tokens', 'cacheWrite'],
    ['cached_input_tokens', 'cacheRead'],
    ['cache_hit_bps', 'hitRate'],
  ] as const
  const compact = new Intl.NumberFormat('en', {
    notation: 'compact',
    maximumFractionDigits: 2,
  })
  const points = series.map(([key]) =>
    stamps.map((stamp) => {
      const row = rows.get(stamp)
      if (!row) return key === 'cache_hit_bps' ? null : 0
      const n = row[key]
      return n == null ? null : key === 'cache_hit_bps' ? n / 100 : n
    })
  )
  const labels = stamps.map((stamp) => time.format(stamp))
  return (
    <section
      className='relative min-w-0 overflow-hidden rounded-xl border bg-card p-4'
      aria-labelledby='usage-trend-title'
    >
      <h2 id='usage-trend-title' className='mb-2 text-sm font-semibold'>
        {tr('tokenTrend')}
      </h2>
      <TelemetryChart
        label={tr('tokenTrend')}
        className='h-64'
        option={(p) => ({
          color: p.colors,
          legend: { type: 'scroll', top: 0, textStyle: { color: p.text } },
          grid: { left: 6, right: 6, top: 44, bottom: 6, containLabel: true },
          tooltip: {
            trigger: 'axis',
            confine: true,
            renderMode: 'richText',
            formatter: (raw: unknown) => {
              const entries = raw as {
                seriesIndex: number
                dataIndex: number
                value: number | null
                seriesName: string
              }[]
              if (!Array.isArray(entries) || !entries.length) return ''
              const i = entries[0].dataIndex
              return [
                labels[i],
                ...entries.map(
                  (e) =>
                    e.seriesName +
                    '  ' +
                    (e.value == null
                      ? '—'
                      : e.seriesIndex === 4
                        ? e.value + '%'
                        : compact.format(e.value))
                ),
                tr('charge') +
                  '  ' +
                  formatUsd(
                    rows.get(stamps[i])?.retail_charge_usd ??
                      (rows.has(stamps[i]) ? null : '0'),
                    i18n.language
                  ),
              ].join('\n')
            },
          },
          xAxis: {
            type: 'category',
            data: labels,
            boundaryGap: false,
            axisLabel: { hideOverlap: true, color: p.text },
          },
          yAxis: [
            {
              type: 'value',
              min: 0,
              axisLabel: {
                formatter: (v: number) => compact.format(v),
                color: p.text,
              },
              splitLine: { lineStyle: { color: p.grid } },
            },
            {
              type: 'value',
              min: 0,
              max: 100,
              axisLabel: { formatter: '{value}%', color: p.text },
              splitLine: { show: false },
            },
          ],
          series: series.map(([key, name], i) => ({
            id: key,
            name: tr(name),
            type: 'line',
            data: points[i],
            yAxisIndex: i === 4 ? 1 : 0,
            showSymbol: stamps.length <= 32,
            symbolSize: 4,
            lineStyle: { width: 2, type: i === 4 ? 'dashed' : 'solid' },
            connectNulls: false,
          })),
        })}
      />
      <table className='sr-only'>
        <caption>{tr('tokenTrend')}</caption>
        <thead>
          <tr>
            <th>{tr('time')}</th>
            {series.map(([k, n]) => (
              <th key={k}>{tr(n)}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {stamps.map((stamp, i) => (
            <tr key={stamp}>
              <th>{labels[i]}</th>
              {points.map((s, j) => (
                <td key={j}>
                  {s[i] ?? '—'}
                  {j === 4 && s[i] != null ? '%' : ''}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  )
}
