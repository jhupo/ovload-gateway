import { useTranslation } from 'react-i18next'
import type { PaymentQuote, RechargeMethod } from '@/api/payments'
import { amountFormatter } from '@/lib/amount'
import { formatUsd } from '@/lib/usd'
import { useWorkspaceProfile } from '@/hooks/use-workspace-profile'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'

export function BalanceCheckout({
  balanceUsd,
  method,
  quote,
  calculating = false,
  disabled,
}: {
  method?: RechargeMethod
  balanceUsd?: string
  quote?: PaymentQuote
  calculating?: boolean
  disabled: boolean
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`userRecharge.${key}`)
  const { profile } = useWorkspaceProfile()
  const unknown = t('featureAvailability.unknown')
  const cny = amountFormatter(i18n.language, { currency: 'CNY' })
  return (
    <Card
      className='min-w-0 gap-0 self-start overflow-hidden rounded-lg py-0 shadow-none'
      data-testid='recharge-order-summary'
    >
      <div className='grid grid-cols-2 gap-3 p-4'>
        <div className='min-w-0 space-y-1'>
          <div className='text-xs text-muted-foreground'>{tr('account')}</div>
          <div className='text-sm font-semibold break-words'>
            {profile.username || unknown}
          </div>
        </div>
        <div className='min-w-0 space-y-1 text-right'>
          <div className='text-xs text-muted-foreground'>{tr('balance')}</div>
          <div className='text-sm font-semibold break-words tabular-nums'>
            {formatUsd(balanceUsd, i18n.language)}
          </div>
        </div>
      </div>
      <dl className='grid grid-cols-2 gap-3 border-y bg-muted/40 p-4'>
        <div className='min-w-0 space-y-1'>
          <dt className='text-xs text-muted-foreground'>{tr('total')}</dt>
          <dd
            className='text-xl font-semibold wrap-anywhere tabular-nums'
            data-testid='recharge-payment-total'
          >
            {calculating ? (
              <Skeleton className='h-7 w-20' aria-hidden='true' />
            ) : quote ? (
              cny.format(Number(quote.totalCny))
            ) : (
              unknown
            )}
          </dd>
        </div>
        <div className='min-w-0 space-y-1 text-right'>
          <dt className='text-xs text-muted-foreground'>{tr('credit')} · USD</dt>
          <dd
            className='text-xl font-semibold wrap-anywhere tabular-nums'
            data-testid='recharge-credit'
          >
            {calculating ? (
              <Skeleton className='ms-auto h-7 w-20' aria-hidden='true' />
            ) : quote ? (
              formatUsd(quote.creditUsd, i18n.language)
            ) : (
              unknown
            )}
          </dd>
        </div>
      </dl>
      <div className='space-y-4 p-4'>
        <h4 className='sr-only'>{tr('review')}</h4>
        <dl className='space-y-3 text-sm'>
          <div className='flex flex-wrap justify-between gap-2'>
            <dt className='text-muted-foreground'>{tr('method')}</dt>
            <dd data-testid='recharge-selected-method'>
              {method ? tr(method) : unknown}
            </dd>
          </div>
          {(['amount', 'fee'] as const).map((key) => (
            <div key={key} className='flex flex-wrap justify-between gap-2'>
              <dt className='text-muted-foreground'>{tr(key)}</dt>
              <dd className='tabular-nums'>
                {quote ? cny.format(Number(quote[`${key}Cny`])) : unknown}
              </dd>
            </div>
          ))}
        </dl>
        <div className='space-y-3 border-t pt-3'>
          <Button
            type='submit'
            className='w-full'
            disabled={disabled || calculating}
          >
            {tr('confirmPayment')}
          </Button>
        </div>
      </div>
    </Card>
  )
}
