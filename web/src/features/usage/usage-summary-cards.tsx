import { Activity, Coins, FileText, Timer } from 'lucide-react'
import { MetricCard } from '@/components/metric-card'
import { useTranslation } from 'react-i18next'
import type { UsageSummary } from '@/api/observability'
import { formatUsd } from '@/lib/usd'
import { Skeleton } from '@/components/ui/skeleton'

function splitLatency(
  ms: number | null | undefined,
  fallbackText: string | undefined
): { value: string; unit?: string } {
  if (ms == null || !Number.isFinite(ms) || ms < 0) {
    if (!fallbackText || fallbackText === '—') return { value: '—' }
    const match = fallbackText.trim().match(/^([\d.,]+)\s*([a-zA-Z]+)$/)
    if (match) return { value: match[1], unit: match[2] }
    return { value: fallbackText }
  }
  if (ms < 1_000) return { value: String(Math.round(ms)), unit: 'ms' }
  if (ms < 60_000) return { value: (ms / 1_000).toFixed(2), unit: 's' }
  if (ms < 3_600_000) return { value: (ms / 60_000).toFixed(1), unit: 'min' }
  return { value: (ms / 3_600_000).toFixed(1), unit: 'h' }
}

export function UsageSummaryCards({
  data,
  loading,
}: {
  data: UsageSummary | undefined
  loading?: boolean
}) {
  const { t, i18n } = useTranslation()
  const number = (value: number) =>
    new Intl.NumberFormat(i18n.language).format(value)

  const totalReq = data?.logicalRequests.requestCount ?? 0
  const successReq = data?.logicalRequests.successCount ?? 0
  const successRate =
    totalReq > 0 ? `${((successReq / totalReq) * 100).toFixed(1)}%` : '—'

  const primaryCost = data?.attempts.costs.find(
    (cost) => cost.currency.toUpperCase() === 'USD'
  )
  const upstreamCostDisplay = primaryCost
    ? formatUsd(primaryCost.estimatedAmount, i18n.language)
    : data?.attempts.costs.length
      ? data.attempts.costs
          .map((cost) => `${cost.currency} ${cost.estimatedAmount}`)
          .join(' / ')
      : '$0.00'
  const retailChargeDisplay = formatUsd(data?.retailChargeUsd, i18n.language)
  const primaryCostDisplay = data?.retailChargeUsd != null
    ? retailChargeDisplay
    : upstreamCostDisplay
  const latency = splitLatency(
    data?.averageLatencyMsValue,
    data?.averageLatencyMs
  )

  const cards = [
    {
      key: 'requests',
      label: t('usage.requests'),
      icon: Activity,
      tone: 'bg-blue-500/10 text-blue-600 dark:bg-blue-500/15 dark:text-blue-400',
      value: data?.totalRequests ?? '0',
      unit: undefined,
      detail: `${t('usage.success')} ${number(successReq)} · ${t('accounts.success')} ${successRate}`,
    },
    {
      key: 'tokens',
      label: t('dashboard.totalTokens'),
      icon: FileText,
      tone: 'bg-emerald-500/10 text-emerald-600 dark:bg-emerald-500/15 dark:text-emerald-400',
      value: data?.totalTokens ?? '0',
      unit: undefined,
      detail: `${t('usage.input')} ${data?.inputTokens ?? '0'} · ${t('usage.output')} ${data?.outputTokens ?? '0'} · ${t('usage.cacheRead')} ${data?.cachedInputTokens ?? '0'}`,
    },
    {
      key: 'cost',
      label: data?.retailChargeUsd != null ? t('usage.charge') : t('usage.cost'),
      icon: Coins,
      tone: 'bg-amber-500/10 text-amber-600 dark:bg-amber-500/15 dark:text-amber-400',
      value: primaryCostDisplay,
      unit: undefined,
      detail: `${t('usage.upstreamCost')} ${upstreamCostDisplay}`,
    },
    {
      key: 'latency',
      label: t('usage.averageDuration'),
      icon: Timer,
      tone: 'bg-cyan-500/10 text-cyan-600 dark:bg-cyan-500/15 dark:text-cyan-400',
      value: latency.value,
      unit: latency.unit,
      detail: `${t('usage.averageFirstToken')} ${data?.averageFirstTokenMs ?? '—'}`,
    },
  ]

  return (
    <dl
      aria-label={t('adminObservability.periodTotals')}
      className='grid grid-cols-2 gap-2.5 sm:gap-3 xl:grid-cols-4'
    >
      {cards.map(({ key, label, icon: Icon, tone, value, unit, detail }) => (
        <MetricCard
          key={key}
          reveal
          label={label}
          icon={<Icon />}
          iconClassName={tone}
          value={loading && !data ? (
            <Skeleton className='my-1.5 h-6 w-20 max-w-full motion-reduce:animate-none sm:w-24' />
          ) : !data ? '—' : unit ? `${value} ${unit}` : value}
          detail={data ? detail : '—'}
        />
      ))}
    </dl>
  )
}
