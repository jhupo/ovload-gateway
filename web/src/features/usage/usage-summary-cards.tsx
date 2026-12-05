import { Activity, Coins, FileText, Timer } from 'lucide-react'
import { motion } from 'motion/react'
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
      label: t('usage.cost'),
      icon: Coins,
      tone: 'bg-amber-500/10 text-amber-600 dark:bg-amber-500/15 dark:text-amber-400',
      value: upstreamCostDisplay,
      unit: undefined,
      detail: `${t('usage.charge')} ${retailChargeDisplay}`,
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
    <section
      aria-label={t('adminObservability.periodTotals')}
      className='grid grid-cols-2 gap-2.5 sm:gap-3 xl:grid-cols-4'
    >
      {cards.map(({ key, label, icon: Icon, tone, value, unit, detail }, idx) => (
        <motion.article
          key={key}
          initial={{ opacity: 0, y: 10 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.24, delay: idx * 0.04, ease: [0.22, 1, 0.36, 1] }}
          className='group flex min-w-0 flex-col justify-between rounded-xl border border-border/70 bg-card p-3 shadow-xs transition-all duration-200 hover:-translate-y-0.5 hover:border-border hover:shadow-md sm:grid sm:min-h-[88px] sm:grid-cols-[36px_minmax(0,1fr)] sm:items-stretch sm:gap-3 sm:p-4'
        >
          <div className='flex items-center gap-2 sm:contents'>
            <div
              className={`inline-flex size-7 shrink-0 items-center justify-center rounded-lg transition-transform duration-200 group-hover:scale-105 sm:size-9 ${tone}`}
            >
              <Icon className='size-4 sm:size-[18px]' aria-hidden='true' />
            </div>
            <span className='block truncate text-xs leading-none font-semibold text-muted-foreground sm:hidden'>
              {label}
            </span>
          </div>
          <div className='mt-2 flex min-w-0 flex-col justify-between sm:mt-0'>
            <span className='hidden text-xs leading-none font-semibold text-muted-foreground sm:block'>
              {label}
            </span>
            {loading && !data ? (
              <Skeleton className='my-1.5 h-6 w-20 sm:my-2 sm:w-24' />
            ) : (
              <strong
                className='my-1.5 block truncate font-mono text-xl leading-none font-extrabold tracking-tight tabular-nums sm:my-2 sm:text-2xl'
                title={unit ? `${value} ${unit}` : value}
              >
                {value}
                {unit && (
                  <span className='ml-0.5 font-sans text-xs font-semibold text-muted-foreground sm:text-sm'>
                    {unit}
                  </span>
                )}
              </strong>
            )}
            <span
              className='block truncate text-[11px] leading-none text-muted-foreground/80 tabular-nums sm:text-xs'
              title={detail}
            >
              {detail}
            </span>
          </div>
        </motion.article>
      ))}
    </section>
  )
}
