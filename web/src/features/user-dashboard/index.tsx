import { RequestErrorToast } from '@/components/request-error-toast'
import { useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import {
  getCustomerOverview,
  getCustomerUsageTrend,
  listCustomerUsage,
} from '@/api/customer-usage'
import { useIdentitySession } from '@/stores/identity-session'
import { addCalendarDays, calendarDate, calendarDayStart } from '@/lib/calendar'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { useWallet } from '@/hooks/use-wallet'
import { Main } from '@/components/layout/main'
import { OverviewCards } from './overview-cards'
import { RecentRequests } from './recent-requests'
import { DashboardTrend, type Period } from './trend'

const recentLimit = 30

function windowFor(period: Period, now: number, timeZone: string) {
  const days = period === 'today' ? 1 : period === '7d' ? 7 : 30
  const date = addCalendarDays(calendarDate(now, timeZone), 1 - days)
  const from = Math.min(calendarDayStart(date, timeZone), now - 1)
  return { from: new Date(from).toISOString(), to: new Date(now).toISOString() }
}

export function UserDashboard() {
  const timeZone = useSiteTimezone()
  return <DashboardContent key={timeZone} timeZone={timeZone} />
}

function DashboardContent({ timeZone }: { timeZone: string }) {
  const { t } = useTranslation()
  const session = useIdentitySession((state) => state.session)
  const [period, setPeriod] = useState<Period>('today')
  const [now, setNow] = useState(Date.now)
  const wallet = useWallet()
  const enabled = session?.audience === 'customer'
  const options = { enabled, retry: false }
  const summary = useQuery({
    ...options,
    queryKey: ['customer-overview', session?.id, timeZone],
    queryFn: ({ signal }) => getCustomerOverview(signal),
    staleTime: 30_000,
    refetchInterval: 60_000,
  })
  const recentFilter = useMemo(
    () => windowFor('30d', now, timeZone),
    [now, timeZone]
  )
  const recent = useQuery({
    ...options,
    queryKey: ['customer-usage-recent', session?.id, recentFilter],
    queryFn: ({ signal }) =>
      listCustomerUsage(recentFilter, undefined, recentLimit, signal),
  })
  const filter = useMemo(
    () => (period === '30d' ? recentFilter : windowFor(period, now, timeZone)),
    [period, now, timeZone, recentFilter]
  )
  const bucket = period === 'today' ? 'hour' : 'day'
  const trend = useQuery({
    ...options,
    queryKey: ['customer-usage-trend', session?.id, period, timeZone, filter, bucket],
    queryFn: ({ signal }) => getCustomerUsageTrend(filter, signal, bucket),
    placeholderData: (previous, query) =>
      query?.queryKey[1] === session?.id &&
      query?.queryKey[2] === period &&
      query?.queryKey[3] === timeZone
        ? previous
        : undefined,
  })
  const busy =
    summary.isFetching ||
    wallet.isFetching ||
    trend.isFetching ||
    recent.isFetching
  function refresh() {
    const next = Date.now()
    setNow(next)
    if (next === now) {
      void recent.refetch()
      void trend.refetch()
    }
    void wallet.refetch()
    void summary.refetch()
  }
  return (
    <Main
      fixed
      className='@container/user-dashboard min-w-0 gap-3 pt-3 [&>[data-slot=page-heading]]:pb-3 lg:gap-2 lg:overflow-y-auto lg:pt-2 lg:pb-1 lg:[&>[data-slot=page-heading]]:pb-1'
    >
      <div data-slot='page-heading'>
        <h1 className='text-2xl font-semibold'>{t('sidebar.dashboard')}</h1>
      </div>
      <div className='grid min-w-0 shrink-0 gap-3 lg:gap-2 lg:[@media(max-height:54rem)]:grid-cols-2'>
        <div className='grid min-w-0 gap-2'>
          <OverviewCards
            data={summary.data}
            balance={wallet.data?.available_usd}
            busy={summary.isFetching || wallet.isFetching}
          />
          {(summary.isError || wallet.isError || trend.isError || recent.isError) && (
            <RequestErrorToast
              message={t(summary.isError || wallet.isError ? 'liveDashboard.overviewUnavailable' : 'liveDashboard.unavailable')}
              retry={refresh}
              busy={busy}
            />
          )}
        </div>
        <DashboardTrend
          data={trend.data}
          period={period}
          timeZone={timeZone}
          filter={filter}
          onPeriodChange={setPeriod}
          refresh={refresh}
          busy={busy}
          loading={trend.isPending}
        />
      </div>
      <RecentRequests
        items={recent.data?.items ?? []}
        loading={recent.isPending}
        error={recent.isError}
      />
    </Main>
  )
}
