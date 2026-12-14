import { ArrowRight, ChevronDown } from 'lucide-react'
import { createPortal } from 'react-dom'
import { useTranslation } from 'react-i18next'
import type { PaymentQuote, RechargeMethod } from '@/api/payments'
import { amountFormatter } from '@/lib/amount'
import { formatUsd } from '@/lib/usd'
import { useIsMobile } from '@/hooks/use-mobile'
import { useWorkspaceProfile } from '@/hooks/use-workspace-profile'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/ui/collapsible'
import { Skeleton } from '@/components/ui/skeleton'
import { MobileSettingsActions } from '@/components/settings-actions'

export function BalanceCheckout({
  method,
  simulation,
  quote,
  calculating,
  disabled,
}: {
  method: RechargeMethod
  simulation: boolean
  quote?: PaymentQuote
  calculating: boolean
  disabled: boolean
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`userRecharge.${key}`)
  const { profile } = useWorkspaceProfile()
  const mobile = useIsMobile()
  const cny = amountFormatter(i18n.language, { currency: 'CNY' })
  const fee = quote ? cny.format(Number(quote.feeCny)) : '—'
  const details = (
    <dl className='grid min-w-0 gap-3 text-sm sm:gap-4 [&_dd]:min-w-0 [&_dd]:text-end [&_dd]:font-medium [&_dd]:wrap-anywhere [&_dd]:tabular-nums [&_dt]:text-muted-foreground [&>div]:flex [&>div]:justify-between [&>div]:gap-3'>
      <div>
        <dt>{tr('account')}</dt>
        <dd>{profile.username || t('featureAvailability.unknown')}</dd>
      </div>
      <div>
        <dt>{tr('method')}</dt>
        <dd data-testid='recharge-selected-method'>{tr(method)}</dd>
      </div>
      <div>
        <dt>{tr('amount')}</dt>
        <dd>{quote ? cny.format(Number(quote.amountCny)) : '—'}</dd>
      </div>
      <div>
        <dt>{tr('fee')}</dt>
        <dd>{fee}</dd>
      </div>
      <div className='border-t pt-4'>
        <dt>{tr('bonus')}</dt>
        <dd className='text-emerald-700 dark:text-emerald-400'>
          {quote && Number(quote.bonusPercent) > 0
            ? `+${formatUsd(quote.bonusUsd, i18n.language)} (${Number(quote.bonusPercent)}%)`
            : '—'}
        </dd>
      </div>
      {!mobile && (
        <div className='items-center border-b pb-4'>
          <dt>{tr('credited')} · USD</dt>
          <dd className='text-xl' data-testid='recharge-credit'>
            {calculating ? (
              <Skeleton className='h-7 w-20' />
            ) : (
              formatUsd(quote?.creditUsd, i18n.language)
            )}
          </dd>
        </div>
      )}
    </dl>
  )
  const button = (
    <Button
      form='balance-payment'
      type='submit'
      disabled={disabled}
      className='h-11 w-full max-[360px]:text-xs max-md:px-2'
    >
      {tr(simulation ? 'previewPayment' : 'confirmPayment')}
      <ArrowRight className='max-[400px]:hidden' />
    </Button>
  )
  const total = (
    <strong
      data-testid='recharge-payment-total'
      className='min-w-0 wrap-anywhere tabular-nums'
    >
      {calculating ? (
        <Skeleton className='h-6 w-20' />
      ) : quote ? (
        cny.format(Number(quote.totalCny))
      ) : (
        '—'
      )}
    </strong>
  )
  if (mobile)
    return (
      <Card className='min-w-0 gap-0 p-0' data-testid='recharge-order-summary'>
        <Collapsible>
          <CollapsibleTrigger className='group flex min-h-13 w-full flex-wrap items-center gap-2 px-4 py-2 text-sm'>
            {tr('review')}
            <span className='ms-auto text-xs text-muted-foreground'>
              {tr('fee')} {fee}
            </span>
            <ChevronDown className='size-4 group-data-[state=open]:rotate-180' />
          </CollapsibleTrigger>
          <CollapsibleContent className='px-4 pb-4'>
            {details}
          </CollapsibleContent>
        </Collapsible>
        {createPortal(
          <MobileSettingsActions className='flex-nowrap items-center gap-3 [&>button]:max-w-1/2'>
            <div
              className='max-w-[55%] min-w-0 text-xs'
              aria-live='polite'
              aria-busy={calculating}
            >
              <div className='flex flex-wrap items-baseline gap-x-1 text-xs [&_strong]:text-base'>
                {tr('due')}
                {total}
              </div>
              <div className='text-muted-foreground'>
                {tr('credited')}{' '}
                <strong
                  className='wrap-anywhere text-emerald-700 tabular-nums dark:text-emerald-400'
                  data-testid='recharge-credit'
                >
                  {calculating
                    ? '…'
                    : formatUsd(quote?.creditUsd, i18n.language)}
                </strong>
              </div>
            </div>
            {button}
          </MobileSettingsActions>,
          document.body
        )}
      </Card>
    )
  return (
    <Card className='min-w-0 gap-5 p-6' data-testid='recharge-order-summary'>
      <h2 className='font-semibold'>{tr('review')}</h2>
      {details}
      <div
        className='mt-auto flex flex-wrap items-center justify-between gap-2 text-sm [&_strong]:text-2xl'
        aria-live='polite'
        aria-busy={calculating}
      >
        {tr('total')}
        {total}
      </div>
      {button}
    </Card>
  )
}
