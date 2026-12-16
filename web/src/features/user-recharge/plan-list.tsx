import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ArrowRight, Timer, Box, Check, Gem, Layers, PackageOpen } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { Plan } from '@/api/contracts/commerce'
import { payments, type RechargeMethod } from '@/api/payments'
import { useIdentitySession } from '@/stores/identity-session'
import { amountFormatter } from '@/lib/amount'
import { useCommercePage } from '@/hooks/use-commerce-page'
import { useMoneyFormat } from '@/hooks/use-money-format'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { ServerPagination } from '@/components/data-table/server-pagination'
import { QueryState } from '@/components/query-state'
import { PaymentMethods } from './payment-methods'
import type { PaymentOrderState } from './use-payment-order'

const icons = [
  { Icon: Box, color: 'bg-sky-500/10 text-sky-600 dark:text-sky-400' },
  {
    Icon: Layers,
    color: 'bg-violet-500/10 text-violet-600 dark:text-violet-400',
  },
  {
    Icon: Gem,
    color: 'bg-emerald-500/10 text-emerald-700 dark:text-emerald-400',
  },
]

export function PlanList({
  methods,
  simulation,
  checkout,
}: {
  methods: RechargeMethod[]
  simulation: boolean
  checkout: PaymentOrderState
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`userRecharge.${key}`)
  const money = useMoneyFormat()
  const {
    plans: published,
    fetching,
    ready,
    error,
    refresh,
    tableState,
  } = useCommercePage('plans')
  const owner = useIdentitySession((s) => s.session?.id)
  const busy = checkout.pending || !!checkout.intent || fetching || !!error
  const [selected, setSelected] = useState<Plan | null>(null)
  const [preferred, setPreferred] = useState<RechargeMethod>()
  const method =
    preferred && methods.includes(preferred) ? preferred : methods[0]
  const cny = amountFormatter(i18n.language, { currency: 'CNY' })
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    const deadlines = [...published, selected].flatMap((p) =>
      p?.saleEndsAt ? [Date.parse(p.saleEndsAt)] : []
    ).filter((end) => end > now)
    if (!deadlines.length) return
    const end = Math.min(...deadlines)
    const timer = window.setTimeout(() => {
      const next = Date.now()
      setNow(next)
      if (next >= end) void refresh()
    }, Math.min(2_147_483_647, Math.max(0, end - Date.now())))
    return () => window.clearTimeout(timer)
  }, [published, selected, now, refresh])
  const expired = !!selected?.saleEndsAt && Date.parse(selected.saleEndsAt) <= now
  const planId = selected?.id
  const revision = selected?.revision
  const quote = useQuery({
    queryKey: ['subscription-quote', owner, planId, revision, method, simulation],
    enabled: !expired && !!planId && revision !== undefined && !!method,
    queryFn: ({ signal }) => {
      if (!planId || revision === undefined)
        throw new Error('Missing plan revision')
      return payments.quotePlan({ planId, revision, method }, signal)
    },
    staleTime: 0,
    retry: false,
  })
  const price = quote.isSuccess && !quote.isFetching ? quote.data : undefined
  const preview = simulation || !!price?.simulation
  async function purchase() {
    if (expired || (selected?.saleEndsAt && Date.parse(selected.saleEndsAt) <= Date.now())) return
    if (busy || !price || !planId || revision === undefined || !method) return
    if (!checkout.canCheckout(price.mobileRedirect)) return
    if (preview) {
      checkout.startPreview({ method, totalCny: price.totalCny, planName: selected?.name }, price.mobileRedirect)
      setSelected(null)
      return
    }
    const result = await checkout.submitIntent({
      planId,
      revision,
      method,
      settingsRevision: price.settingsRevision,
      idempotencyKey: crypto.randomUUID(),
      mobile: checkout.mobileBrowser(),
    })
    setSelected(null)
    if (!result) void refresh()
  }
  return (
    <div className='space-y-4'>
      {(!ready || error) && (
        <QueryState error={error} retry={refresh} busy={fetching} />
      )}
      {ready && published.length === 0 && (
        <div className='flex min-h-60 flex-col items-center justify-center gap-3 text-sm text-muted-foreground'>
          <PackageOpen className='size-6' aria-hidden='true' />
          {t('commerce.noPlans')}
        </div>
      )}
      <div className='grid items-stretch gap-4 @2xl/recharge:grid-cols-2 @5xl/recharge:grid-cols-3'>
        {published.map((plan, index) => {
          const ended = !!plan.saleEndsAt && Date.parse(plan.saleEndsAt) <= now
          const highlight = !ended && (!!plan.saleEndsAt || plan.originalPriceCents > plan.priceCents)
          const { Icon, color } = icons[index % icons.length]
          return (
            <Card
              key={plan.id}
              className={`relative isolate min-w-0 gap-5 rounded-2xl p-5 shadow-none transition-shadow hover:shadow-md sm:p-6 @2xl/recharge:row-span-5 @2xl/recharge:grid @2xl/recharge:grid-rows-subgrid ${highlight ? 'plan-shine' : ''}`}
              data-testid='available-plan'
            >
              <div className='flex items-center gap-3'>
                <div
                  className={`grid size-10 shrink-0 place-items-center rounded-xl ${color}`}
                >
                  <Icon className='size-5' aria-hidden />
                </div>
                <div className='min-w-0 space-y-1 wrap-anywhere'>
                  <h3 className='flex flex-wrap items-center gap-2 text-lg font-semibold tracking-tight'>{plan.name}
                    {plan.saleEndsAt && <Badge variant='secondary' className='gap-1 bg-badge-warning text-badge-warning-foreground'><Timer className='size-3' />{t(ended ? 'workspaceUi.ended' : 'workspaceUi.offer')}</Badge>}
                  </h3>
                  {plan.saleEndsAt && <time dateTime={plan.saleEndsAt} className='block text-xs tabular-nums text-muted-foreground'>{t('workspaceUi.deadline', { date: new Date(plan.saleEndsAt).toLocaleString(i18n.language, { dateStyle: 'medium', timeStyle: 'short' }) })} · {t('workspaceUi.local')}</time>}
                  {plan.description && (
                    <p className='text-sm text-muted-foreground'>
                      {plan.description}
                    </p>
                  )}
                </div>
              </div>
              <div className='flex flex-wrap items-baseline gap-x-2 gap-y-1'>
                <span className='text-3xl font-semibold tabular-nums'>
                  {money(plan.priceCents)}
                </span>
                <span className='text-sm text-muted-foreground'>
                  / {t('userRecharge.duration', { count: plan.days })}
                </span>
                {plan.originalPriceCents > plan.priceCents && (
                  <>
                    <del className='text-xs text-muted-foreground tabular-nums'>
                      {money(plan.originalPriceCents)}
                    </del>
                    <Badge
                      variant='secondary'
                      className='ms-auto bg-emerald-500/10 text-emerald-700 dark:text-emerald-400'
                    >
                      {t('userRecharge.savings', {
                        amount: money(
                          plan.originalPriceCents - plan.priceCents
                        ),
                      })}
                    </Badge>
                  </>
                )}
              </div>
              <dl className='space-y-3 border-y py-4 text-sm'>
                {(['daily', 'weekly', 'monthly'] as const).map((period) => (
                  <div
                    className='flex flex-wrap justify-between gap-2'
                    key={period}
                  >
                    <dt className='text-muted-foreground'>{tr(period)}</dt>
                    <dd className='font-medium tabular-nums'>
                      {plan.unlimited[period]
                        ? tr('unlimited')
                        : money(plan[`${period}Cents`])}
                    </dd>
                  </div>
                ))}
              </dl>
              <ul className='space-y-2 text-sm break-words @max-2xl/recharge:empty:hidden'>
                {plan.features
                  .split('\n')
                  .filter((line) => line.trim())
                  .map((line, index) => (
                    <li key={index} className='flex gap-2 wrap-anywhere'>
                      <Check
                        aria-hidden
                        className='mt-0.5 size-4 shrink-0 text-emerald-600'
                      />
                      {line}
                    </li>
                  ))}
              </ul>
              <Button
                variant={highlight ? 'default' : 'outline'}
                className='mt-auto h-10 w-full'
                disabled={busy || ended || plan.revision === undefined}
                onClick={() => setSelected(plan)}
              >
                {t('commerce.buyPlan')}
                <ArrowRight className='size-4' />
              </Button>
            </Card>
          )
        })}
      </div>
      {tableState.total > tableState.pagination.pageSize && (
        <ServerPagination state={tableState} />
      )}
      <ConfirmDialog
        open={!!selected}
        onOpenChange={(open) => !open && setSelected(null)}
        title={tr('planCheckout')}
        className='max-h-[90dvh] overflow-y-auto'
        desc={
          <span className='wrap-anywhere'>
            {selected?.name} ·{' '}
            {t('userRecharge.duration', { count: selected?.days })}
          </span>
        }
        confirmText={tr(preview ? 'previewPayment' : 'confirmPayment')}
        disabled={busy || expired || !price}
        isLoading={checkout.pending}
        handleConfirm={() => void purchase()}
      >
        {expired && <p role="status">{t('workspaceUi.ended')}</p>}
        <PaymentMethods
          methods={methods}
          selected={method}
          onSelect={setPreferred}
          disabled={checkout.pending}
        />
        {quote.isError && (
          <QueryState
            error={quote.error}
            retry={quote.refetch}
            busy={quote.isFetching}
          />
        )}
        <dl
          aria-live='polite'
          aria-busy={quote.isFetching}
          className='grid gap-3 border-t pt-4 text-sm tabular-nums [&_dt]:text-muted-foreground [&>div]:flex [&>div]:flex-wrap [&>div]:items-center [&>div]:justify-between [&>div]:gap-2'
        >
          <div>
            <dt>{tr('planPrice')}</dt>
            <dd>{money(selected?.priceCents ?? 0)}</dd>
          </div>
          <div>
            <dt>{tr('rate')}</dt>
            <dd>{price ? `1 USD = ${price.subscriptionRate} CNY` : '—'}</dd>
          </div>
          <div>
            <dt>{tr('amount')}</dt>
            <dd>{price ? cny.format(Number(price.amountCny)) : '—'}</dd>
          </div>
          <div>
            <dt>{tr('fee')}</dt>
            <dd>{price ? cny.format(Number(price.feeCny)) : '—'}</dd>
          </div>
          <div className='border-t pt-3'>
            <dt>{tr('total')}</dt>
            <dd className='text-xl font-semibold'>
              {price ? cny.format(Number(price.totalCny)) : '—'}
            </dd>
          </div>
        </dl>
      </ConfirmDialog>
    </div>
  )
}
