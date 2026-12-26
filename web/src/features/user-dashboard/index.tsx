import { RequestErrorToast } from '@/components/request-error-toast'
import { useEffect, useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import {
  type CustomerUsageFilter,
  getCustomerOverview,
  getCustomerUsageTrend,
  listCustomerUsage,
} from '@/api/customer-usage'
import { useIdentitySession } from '@/stores/identity-session'
import { addCalendarDays, calendarDate, calendarDayStart } from '@/lib/calendar'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { useWallet } from '@/hooks/use-wallet'
import { Main } from '@/components/layout/main'
import { OverviewCards } from './overview-cards'
import { RecentRequests } from './recent-requests'
import { DashboardTrend } from './trend'

const recentLimit = 30

function windowFor(days: number, now: number, timeZone: string) {
  const date = addCalendarDays(calendarDate(now, timeZone), 1 - days)
  const from = Math.min(calendarDayStart(date, timeZone), now - 1)
  return { from: new Date(from).toISOString(), to: new Date(now).toISOString() }
}

export function UserDashboard() {
  const { t } = useTranslation()
  const siteIdentity = useSiteIdentity()
  const timeZone = siteIdentity.data?.timezone ?? 'Asia/Shanghai'
  const session = useIdentitySession((state) => state.session)
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 60_000)
    return () => window.clearInterval(timer)
  }, [])
  const wallet = useWallet()
  const enabled = session?.audience === 'customer'
  const windowEnabled = enabled && !siteIdentity.isPending
  const options = { enabled, retry: false }
  const summary = useQuery({
    ...options,
    queryKey: ['customer-overview', session?.id],
    queryFn: ({ signal }) => getCustomerOverview(signal),
    staleTime: 30_000,
    refetchInterval: 60_000,
  })
  const recentFilter = useMemo(
    () => windowFor(30, now, timeZone),
    [now, timeZone]
  )
  const recent = useQuery<Awaited<ReturnType<typeof listCustomerUsage>>>({
    ...options,
    enabled: windowEnabled,
    queryKey: ['customer-usage-recent', session?.id, recentFilter],
    placeholderData: (previous, query) => query?.queryKey[1] === session?.id ? previous : undefined,
    queryFn: ({ signal }) =>
      listCustomerUsage(recentFilter, undefined, recentLimit, signal),
  })
  const filter = useMemo(() => windowFor(1, now, timeZone), [now, timeZone])
  const trend = useQuery({
    ...options,
    enabled: windowEnabled,
    queryKey: ['customer-usage-trend', session?.id, 'today', timeZone, filter],
    queryFn: ({ signal }) => getCustomerUsageTrend(filter, signal, 'hour'),
    placeholderData: (previous, query) =>
      query?.queryKey[1] === session?.id &&
      query?.queryKey[2] === 'today' &&
      (query.queryKey[4] as CustomerUsageFilter)?.from === filter.from &&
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
    if (next === now && windowEnabled) {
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
          timeZone={timeZone}
          filter={filter}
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
