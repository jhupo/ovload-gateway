import { Activity, Gauge, MessageSquareText, Wallet } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { CustomerOverview } from '@/api/customer-usage'
import { formatBalanceUsd } from '@/lib/usd'
import { Skeleton } from '@/components/ui/skeleton'
import { MetricCard } from '@/components/metric-card'
import { useUsageFormat } from '@/features/user-usage/format'

export function OverviewCards({
  data,
  balance,
  busy,
}: {
  data?: CustomerOverview
  balance?: string | null
  busy: boolean
}) {
  const { t, i18n } = useTranslation()
  const label = (name: string) => t('dashboardOverview.' + name)
  const format = useUsageFormat()
  const { today, yesterday, lifetime, minute } = data ?? {}
  const percent = new Intl.NumberFormat(i18n.language, {
    style: 'percent',
    maximumFractionDigits: 2,
  })
  const comparison = new Intl.NumberFormat(i18n.language, {
    style: 'percent',
    maximumFractionDigits: 1,
    signDisplay: 'exceptZero',
  })
  const vsYesterday = (current?: number | null, previous?: number | null) =>
    current != null && previous != null && previous > 0
      ? t('dashboardOverview.vsYesterday', {
          value: comparison.format((current - previous) / previous),
        })
      : undefined
  const pendingValue = <Skeleton className='my-1 h-5 w-20 max-w-full sm:h-6' />
  const loading = busy && !data
  const success =
    today?.completed && today.succeeded != null
      ? percent.format(today.succeeded / today.completed)
      : '—'

  return (
    <dl
      data-testid='customer-overview'
      aria-busy={busy}
      className='grid grid-cols-2 gap-2 sm:gap-3 lg:grid-cols-4 lg:gap-2 max-lg:@4xl/user-dashboard:grid-cols-4 max-sm:[&>[data-slot=card]]:p-2 lg:[&>[data-slot=card]]:py-2 lg:[@media(max-height:54rem)]:grid-cols-2 lg:[@media(max-height:54rem)]:[&>[data-slot=card]>dd:first-of-type]:text-xl lg:[@media(max-height:54rem)]:[&>[data-slot=card]]:gap-0.5 lg:[@media(max-height:54rem)]:[&>[data-slot=card]]:p-1.5'
    >
      <MetricCard
        label={label('available')}
        icon={<Wallet />}
        iconClassName='bg-emerald-500/10 text-emerald-600 dark:bg-emerald-500/15 dark:text-emerald-400'
        value={busy && balance === undefined ? pendingValue : formatBalanceUsd(balance, i18n.language)}
        footer={[
          [label('spend'), format.money(today?.settled)],
          [label('totalSpend'), format.money(lifetime?.settled)],
        ]}
      />
      <MetricCard
        label={label('requests')}
        icon={<Activity />}
        iconClassName='bg-amber-500/10 text-amber-600 dark:bg-amber-500/15 dark:text-amber-400'
        value={loading ? pendingValue : format.number(today?.requests)}
        detail={
          vsYesterday(today?.requests, yesterday?.requests) ??
          `${label('allRequests')} ${format.compact(lifetime?.requests)}`
        }
        footer={[
          [label('successRate'), success],
          [label('errors'), format.number(today?.failed)],
        ]}
      />
      <MetricCard
        label={label('todayTokens')}
        icon={<MessageSquareText />}
        iconClassName='bg-violet-500/10 text-violet-600 dark:bg-violet-500/15 dark:text-violet-400'
        value={loading ? pendingValue : format.compact(today?.total)}
        detail={
          vsYesterday(today?.total, yesterday?.total) ??
          `${label('totalTokens')} ${format.compact(lifetime?.total)}`
        }
        footer={[
          [label('input'), format.compact(today?.input)],
          [label('output'), format.compact(today?.output)],
        ]}
      />
      <MetricCard
        label={label('latency')}
        icon={<Gauge />}
        iconClassName='bg-cyan-500/10 text-cyan-600 dark:bg-cyan-500/15 dark:text-cyan-400'
        value={loading ? pendingValue : format.duration(today?.latency_ms)}
        detail={`TTFT ${format.duration(today?.first_token_ms)}`}
        footer={[
          ['RPM', format.number(minute?.requests)],
          ['TPM', format.compact(minute?.total)],
        ]}
      />
    </dl>
  )
}
