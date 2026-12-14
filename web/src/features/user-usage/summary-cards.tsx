import { useTranslation } from 'react-i18next'
import type { CustomerUsageSummary } from '@/api/customer-usage'
import { useUsageFormat } from './format'
import { Skeleton } from '@/components/ui/skeleton'
import { MetricCard } from '@/components/metric-card'

export function UsageSummaryCards({
  summary,
  loading,
}: {
  loading: boolean
  summary?: CustomerUsageSummary
}) {
  const { t } = useTranslation(),
    format = useUsageFormat()
  const tr = (key: string) => t('liveUsage.' + key)
  const quantity = (n: number | null | undefined) =>
    format.compact(summary?.requests === 0 ? 0 : n)
  const metrics = [
    {
      id: 'requests',
      value: format.number(summary?.requests),
      detail: tr('inRange'),
    },
    {
      id: 'totalTokens',
      value: quantity(summary?.total_tokens),
      detail: [
        [tr('input'), quantity(summary?.input_tokens)],
        [tr('output'), quantity(summary?.output_tokens)],
        [tr('cacheRead'), quantity(summary?.cached_input_tokens)],
      ]
        .map((x) => x.join(' '))
        .join(' / '),
    },
    {
      id: 'charge',
      value: format.money(
        summary?.retail_charge_usd ??
          (summary?.settled_requests === 0 ? '0' : null)
      ),
      detail:
        tr('settledRequests') + ' ' + format.number(summary?.settled_requests),
    },
    {
      id: 'avgLatency',
      value: format.duration(summary?.avg_latency_ms),
      detail: '',
    },
  ]
  return (
    <dl
      data-testid='usage-summary'
      className='grid grid-cols-2 gap-2 max-sm:[&_[data-slot=card]]:p-2 sm:gap-3 @4xl/usage:grid-cols-4'
    >
      {metrics.map(({ id, value, detail }) => (
        <MetricCard
          key={id}
          label={tr(id)}
          value={loading ? <Skeleton className='my-1 h-5 w-20 max-w-full sm:h-6' /> : value}
          detail={loading && detail ? <Skeleton className='h-4 w-3/4' /> : detail}
          testId={'usage-total-' + id}
        />
      ))}
    </dl>
  )
}
