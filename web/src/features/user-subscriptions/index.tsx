import { useCallback, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useCommercePage } from '@/hooks/use-commerce-page'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { ServerPagination } from '@/components/data-table/server-pagination'
import type { ServerFilters } from '@/components/data-table/server-state'
import { QueryState } from '@/components/query-state'
import { type UserSubscription } from './data'
import { SubscriptionDetails } from './details'
import { SubscriptionHistory } from './history-table'
import { SubscriptionCard } from './subscription-card'

export function UserSubscriptions() {
  const { t } = useTranslation()
  const tr = (key: string) => t(`userSubscriptions.${key}`)
  const [view, setView] = useState('current')
  const [filters, setFilters] = useState<ServerFilters>({
    search: '',
    columns: [],
  })
  const status =
    (
      filters.columns.find((c) => c.id === 'status')?.value as
        | string[]
        | undefined
    )?.join(',') || 'history'
  const { records, ready, error, fetching, refresh, tableState } = useCommercePage(
    'records',
    {
      search: view === 'current' ? '' : filters.search,
      status: view === 'current' ? 'current' : status,
    }
  )
  const personalSubscriptions = useMemo<UserSubscription[]>(
    () =>
      records.map((r) => ({
        id: r.id,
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
  const views = useRef<HTMLDivElement>(null)
  const showDetails = useCallback((record: UserSubscription, element: HTMLElement) => {
    trigger.current = element
    setDetails({ record, open: true })
  }, [])
  const warning = error && <QueryState error={error} retry={refresh} busy={fetching} />
  return (
    <>
      <Tabs
        value={view}
        onValueChange={setView}
        className='@container/subscriptions flex min-h-0 min-w-0 flex-1 flex-col gap-5'
      >
        <TabsList
          ref={views}
          aria-label={tr('views')}
          className='grid w-full flex-none grid-cols-2 self-start sm:w-fit'
        >
          <TabsTrigger className='min-h-11 whitespace-normal sm:min-h-8' value='current'>{tr('current')}</TabsTrigger>
          <TabsTrigger className='min-h-11 whitespace-normal sm:min-h-8' value='history'>{tr('history')}</TabsTrigger>
        </TabsList>
        {ready && warning}
        <TabsContent
          value='current'
          className='m-0 flex min-h-0 flex-1 flex-col gap-4 overflow-hidden'
        >
          <div className='min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain'>
            {!ready ? (warning || <QueryState />) : personalSubscriptions.length ? (
              personalSubscriptions.map((record) => (
                <SubscriptionCard
                  key={record.id}
                  record={record}
                  onDetails={showDetails}
                />
              ))
            ) : (
              <div className='flex h-full flex-col items-center justify-center gap-3 text-sm text-muted-foreground'>
                {t('commerce.noSubscriptions')}
              </div>
            )}
          </div>
          <div className='mt-auto shrink-0'>
            <ServerPagination state={tableState} />
          </div>
        </TabsContent>
        <TabsContent
          value='history'
          className='m-0 flex min-h-0 flex-1 flex-col'
        >
          <SubscriptionHistory
            records={personalSubscriptions}
            loading={!ready && !error}
            error={!ready && warning}
            onDetails={showDetails}
            server={tableState}
            onFilterChange={setFilters}
            filters={filters}
          />
        </TabsContent>
      </Tabs>
      {details && (
        <SubscriptionDetails
          record={details.record}
          open={details.open}
          onClose={() => setDetails((current) => current && { ...current, open: false })}
          restoreFocus={() => {
            const source = trigger.current
            const target = source?.isConnected && source.getClientRects().length
              ? source
              : views.current?.querySelector<HTMLButtonElement>('[aria-selected="true"]')
            target?.focus()
            setDetails((current) => current?.open ? current : null)
          }}
        />
      )}
    </>
  )
}
