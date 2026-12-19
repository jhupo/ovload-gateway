import { Clock, Coins, Users, Wallet } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { referralHistoryKind, type ReferralSummary } from '@/api/contracts/engagement'
import { formatBalanceUsd } from '@/lib/usd'
import { MetricCard } from '@/components/metric-card'
import { TabsList, TabsTrigger } from '@/components/ui/tabs'

export type ReferralTotals = Pick<ReferralSummary, 'available' | 'frozen' | 'total' | 'invited'>

export function ReferralOverview({ data }: { data?: ReferralTotals }) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`personalReferrals.${key}`)
  const stats = [
    {
      key: 'available',
      icon: Wallet,
      tone: 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400',
      value: formatBalanceUsd(data?.available, i18n.language),
    },
    {
      key: 'frozenBalance',
      icon: Clock,
      tone: 'bg-amber-500/10 text-amber-600 dark:text-amber-400',
      value: formatBalanceUsd(data?.frozen, i18n.language),
    },
    {
      key: 'total',
      icon: Coins,
      tone: 'bg-violet-500/10 text-violet-600 dark:text-violet-400',
      value: formatBalanceUsd(data?.total, i18n.language),
    },
    {
      key: 'invited',
      icon: Users,
      tone: 'bg-cyan-500/10 text-cyan-600 dark:text-cyan-400',
      value: data?.invited,
    },
  ]
  return (
    <dl
      aria-label={tr('overview')}
      className='grid shrink-0 grid-cols-2 gap-2 @xl/referrals:grid-cols-4 [&_dd]:mt-auto [&_dt]:text-xs @4xl/referrals:[&_dt]:text-sm max-sm:[&>[data-slot=card]]:p-2 sm:[&>[data-slot=card]]:py-2'
    >
      {stats.map(({ key, value, icon: Icon, tone }) => (
        <MetricCard
          key={key}
          label={tr(key)}
          icon={<Icon />}
          iconClassName={tone}
          testId={`referral-${key}`}
          value={data ? value : '—'}
        />
      ))}
    </dl>
  )
}

export function ReferralTabList() {
  const { t } = useTranslation()
  const tr = (key: string) => t(`personalReferrals.${key}`)
  return (
    <TabsList
      aria-label={tr('records')}
      className='grid w-full shrink-0 grid-cols-3 sm:w-fit'
    >
      {referralHistoryKind.options.map((kind) => (
        <TabsTrigger
          key={kind}
          value={kind}
          className='min-h-10 px-1 text-xs sm:min-h-8 sm:px-3 sm:text-sm'
        >
          {tr(kind)}
        </TabsTrigger>
      ))}
    </TabsList>
  )
}
