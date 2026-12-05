import { Box, CircleDollarSign, Clock3, FileText } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { CustomerUsageSummary } from '@/api/customer-usage'
import { useUsageFormat } from './format'

export function UsageSummaryCards({
  summary,
}: {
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
      icon: FileText,
      tone: 'bg-blue-100 text-blue-700 dark:bg-blue-950 dark:text-blue-300',
      value: format.number(summary?.requests),
      detail: tr('inRange'),
    },
    {
      id: 'totalTokens',
      icon: Box,
      tone: 'bg-amber-100 text-amber-700 dark:bg-amber-950 dark:text-amber-300',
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
      icon: CircleDollarSign,
      tone: 'bg-emerald-100 text-emerald-700 dark:bg-emerald-950 dark:text-emerald-300',
      value: format.money(
        summary?.retail_charge_usd ??
          (summary?.settled_requests === 0 ? '0' : null)
      ),
      detail:
        tr('settledRequests') + ' ' + format.number(summary?.settled_requests),
    },
    {
      id: 'avgLatency',
      icon: Clock3,
      tone: 'bg-purple-100 text-purple-700 dark:bg-purple-950 dark:text-purple-300',
      value: format.duration(summary?.avg_latency_ms),
      detail: '',
    },
  ]
  return (
    <dl
      data-testid='usage-summary'
      className='grid gap-3 rounded-2xl bg-linear-to-br from-sky-100/70 to-indigo-50/50 p-3 @md/usage:grid-cols-2 @5xl/usage:grid-cols-4 dark:from-sky-950/40 dark:to-indigo-950/30'
    >
      {metrics.map(({ id, icon: Icon, tone, value, detail }) => (
        <div
          key={id}
          className='relative flex min-h-20 min-w-0 flex-col justify-center rounded-xl border bg-card py-3 ps-14 pe-3 shadow-xs'
        >
          <dt className='text-xs text-muted-foreground'>
            <span
              className={
                'absolute start-3 top-1/2 grid size-8 -translate-y-1/2 place-items-center rounded-lg ' +
                tone
              }
            >
              <Icon className='size-4' aria-hidden='true' />
            </span>
            {tr(id)}
          </dt>
          <dd
            data-testid={'usage-total-' + id}
            className={
              'text-xl font-semibold wrap-anywhere tabular-nums ' +
              (id === 'charge' ? 'text-emerald-700 dark:text-emerald-300' : '')
            }
          >
            {value}
          </dd>
          {detail && (
            <dd className='text-xs leading-relaxed text-muted-foreground'>
              {detail}
            </dd>
          )}
        </div>
      ))}
    </dl>
  )
}
