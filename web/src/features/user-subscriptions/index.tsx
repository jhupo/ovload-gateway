import { useCallback, useMemo, useRef, useState } from 'react'
import { useCommercePage } from '@/hooks/use-commerce-page'
import type { ServerFilters } from '@/components/data-table/server-state'
import { QueryState } from '@/components/query-state'
import { type UserSubscription } from './data'
import { SubscriptionDetails } from './details'
import { SubscriptionTable } from './subscription-table'

export function UserSubscriptions() {
  const [filters, setFilters] = useState<ServerFilters>({
    search: '',
    columns: [],
  })
  const status =
    (
      filters.columns.find((c) => c.id === 'status')?.value as
        | string[]
        | undefined
    )?.join(',') || 'all'
  const { records, ready, error, fetching, refresh, tableState } = useCommercePage(
    'records',
    {
      search: filters.search,
      status,
    }
  )
  const personalSubscriptions = useMemo<UserSubscription[]>(
    () =>
      records.map((r) => ({
        id: r.id,
        displayId: r.displayId,
        plan: r.plan.name,
        priceCents: r.plan.priceCents,
        startsAt: r.start,
        expiresAt: r.end,
        revoked: r.revoked,
        quotas: {
          daily: {
            limitMicros: r.plan.unlimited.daily
              ? null
              : r.plan.dailyCents * 10000,
            usedMicros: r.dailyUsed * 10000,
          },
          weekly: {
            limitMicros: r.plan.unlimited.weekly
              ? null
              : r.plan.weeklyCents * 10000,
            usedMicros: (r.weeklyUsed ?? 0) * 10000,
          },
          monthly: {
            limitMicros: r.plan.unlimited.monthly
              ? null
              : r.plan.monthlyCents * 10000,
            usedMicros: r.monthlyUsed * 10000,
          },
        },
      })),
    [records]
  )
  const [details, setDetails] = useState<{ record: UserSubscription; open: boolean } | null>(null)
  const trigger = useRef<HTMLElement | null>(null)
  const list = useRef<HTMLDivElement>(null)
  const showDetails = useCallback((record: UserSubscription, element: HTMLElement) => {
    trigger.current = element
    setDetails({ record, open: true })
  }, [])
  const warning = error && <QueryState error={error} retry={refresh} busy={fetching} />
  return (
    <>
      <div ref={list} tabIndex={-1} className='flex min-h-0 flex-1 flex-col gap-2 outline-none'>
        {ready && warning}
        <SubscriptionTable
          records={personalSubscriptions}
          loading={!ready && !error}
          error={!ready && warning}
          onDetails={showDetails}
          server={tableState}
          onFilterChange={setFilters}
          filters={filters}
        />
      </div>
      {details && (
        <SubscriptionDetails
          record={details.record}
          open={details.open}
          onClose={() => setDetails((current) => current && { ...current, open: false })}
          restoreFocus={() => {
            const source = trigger.current
            const target = source?.isConnected && source.getClientRects().length
              ? source
              : list.current
            target?.focus()
            setDetails((current) => current?.open ? current : null)
          }}
        />
      )}
    </>
  )
}
