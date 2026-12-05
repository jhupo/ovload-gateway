import { Activity, Banknote, Box, ChartNoAxesColumnIncreasing, CircleDollarSign, Clock3, Database, KeyRound } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { CustomerOverview, OverviewPeriod } from '@/api/customer-usage'
import { formatUsd } from '@/lib/usd'

export function OverviewCards({ data, balance, busy }: {
  data?: CustomerOverview
  balance?: string | null
  busy: boolean
}) {
  const { t, i18n } = useTranslation()
  const label = (name: string) => t('dashboardOverview.' + name)
  const usd = (value?: string | null) => formatUsd(value, i18n.language)
  const number = (value?: number | null) => value == null ? '—' : value.toLocaleString(i18n.language)
  const compact = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 })
  const tokens = (value?: number | null) => value == null ? '—' : compact.format(value)
  const breakdown = (period?: OverviewPeriod) =>
    [label('input') + ' ' + tokens(period?.input), label('output') + ' ' + tokens(period?.output), label('cache') + ' ' + tokens(period?.cached)].join(' / ')
  const { today, lifetime, minute, keys } = data ?? {}
  const cards = [
    { icon: Banknote, tone: 'bg-emerald-100 text-emerald-700 dark:bg-emerald-950 dark:text-emerald-300', accent: 'text-emerald-700 dark:text-emerald-300', label: label('balance'), value: usd(balance), detail: label('available') },
    { icon: KeyRound, tone: 'bg-blue-100 text-blue-700 dark:bg-blue-950 dark:text-blue-300', label: label('keys'), value: number(keys?.total), detail: label('enabled') + ' ' + number(keys?.enabled) },
    { icon: ChartNoAxesColumnIncreasing, tone: 'bg-green-100 text-green-700 dark:bg-green-950 dark:text-green-300', label: label('requests'), value: number(today?.requests), detail: label('lifetime') + ' ' + number(lifetime?.requests) },
    { icon: CircleDollarSign, tone: 'bg-purple-100 text-purple-700 dark:bg-purple-950 dark:text-purple-300', accent: 'text-purple-700 dark:text-purple-300', label: label('spend'), value: usd(today?.settled), detail: label('lifetime') + ' ' + usd(lifetime?.settled) },
    { icon: Box, tone: 'bg-amber-100 text-amber-700 dark:bg-amber-950 dark:text-amber-300', label: label('todayTokens'), value: tokens(today?.total), detail: breakdown(today) },
    { icon: Database, tone: 'bg-indigo-100 text-indigo-700 dark:bg-indigo-950 dark:text-indigo-300', label: label('totalTokens'), value: tokens(lifetime?.total), detail: breakdown(lifetime) },
    { icon: Activity, tone: 'bg-violet-100 text-violet-700 dark:bg-violet-950 dark:text-violet-300', label: label('minute'), value: number(minute?.requests), unit: 'RPM', detail: tokens(minute?.total) + ' TPM' },
    { icon: Clock3, tone: 'bg-rose-100 text-rose-700 dark:bg-rose-950 dark:text-rose-300', label: label('latency'), value: today?.latency_ms == null ? '—' : new Intl.NumberFormat(i18n.language, {maximumFractionDigits: 2}).format(today.latency_ms / 1000), unit: today?.latency_ms == null ? undefined : 's', detail: label('todayUtc') },
  ]
  return (
    <dl data-testid='customer-overview' aria-busy={busy}
      className='grid grid-cols-1 gap-3 rounded-2xl bg-linear-to-br from-sky-100/70 to-indigo-50/50 p-3 @md/user-dashboard:grid-cols-2 @5xl/user-dashboard:grid-cols-4 dark:from-sky-950/40 dark:to-indigo-950/30'>
      {cards.map(({ icon: Icon, tone, accent, label: title, value, unit, detail }) => (
        <div key={title} className='relative flex min-w-0 flex-col justify-center rounded-xl border bg-card py-3 pe-3 ps-14 shadow-xs'>
          <dt className='text-xs text-muted-foreground'>
            <span aria-hidden='true' className={'absolute start-3 top-1/2 grid size-8 -translate-y-1/2 place-items-center rounded-lg ' + tone}><Icon className='size-4' /></span>
            {title}
          </dt>
          <dd className={'min-w-0 text-xl font-semibold wrap-anywhere tabular-nums ' + (accent ?? '')}>
            {value}{unit && <span className='ms-1 text-xs font-medium text-muted-foreground'>{unit}</span>}
          </dd>
          <dd className='mt-0.5 text-xs leading-relaxed wrap-anywhere text-muted-foreground'>{detail}</dd>
        </div>
      ))}
    </dl>
  )
}
