import { useErrorToast } from '@/hooks/use-error-toast'
import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { CircleCheck } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import {
  paymentAmount,
  payments,
  type PaymentConfig,
  type RechargeMethod,
} from '@/api/payments'
import { useIdentitySession } from '@/stores/identity-session'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { FieldLayout } from '@/components/field-layout'
import { QueryState } from '@/components/query-state'
import { BalanceCheckout } from './balance-checkout'
import { PaymentMethods } from './payment-methods'
import type { PaymentOrderState } from './use-payment-order'

function validateAmount(raw: string, isEn: boolean): string | null {
  const trimmed = raw.trim()
  if (!trimmed) return null
  if (/^\d+\.\d{3,}$/.test(trimmed)) {
    return isEn ? 'Up to 2 decimal places allowed.' : '金额最多保留两位小数'
  }
  if (!paymentAmount.safeParse(trimmed).success) {
    return isEn
      ? 'Enter a valid amount (up to 2 decimal places).'
      : '请输入有效的充值金额（最多两位小数）'
  }
  return null
}

export function BalanceForm({
  config,
  checkout,
}: {
  config: PaymentConfig
  checkout: PaymentOrderState
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`userRecharge.${key}`)
  const owner = useIdentitySession((s) => s.session?.id)
  const { intent, pending, submitIntent } = checkout
  const locked = pending || !!intent
  const { methods, minAmount, maxAmount } = config
  const min = Number(minAmount)
  const max = Number(maxAmount)
  const inRange = (value: number) => value >= min && (!max || value <= max)
  const tiers = (config.userOffers.length ? config.userOffers : config.tiers)
    .filter((tier) => inRange(Number(tier.amount)))
    .sort((a, b) => Number(a.amount) - Number(b.amount))
  const [amount, setAmount] = useState(() =>
    intent && 'amount' in intent ? intent.amount : (tiers[0]?.amount ?? '')
  )
  const [touched, setTouched] = useState(false)
  const [preferred, setPreferred] = useState<RechargeMethod | undefined>(
    intent?.method
  )
  const method =
    preferred && methods.includes(preferred) ? preferred : methods[0]
  const [quotedAmount, setQuotedAmount] = useState('')
  const trimmed = amount.trim()
  const limits = { min: `¥${min}`, max: `¥${max}` }
  const range =
    min && max
      ? t('userRecharge.amountLimit', limits)
      : max
        ? t('userRecharge.maximum', limits)
        : min
          ? t('userRecharge.minimum', limits)
          : ''
  const error =
    validateAmount(trimmed, i18n.language.startsWith('en')) ??
    (trimmed && !inRange(Number(trimmed)) ? range : null)
  useErrorToast(touched ? error : null, 'recharge-amount')
  const valid = !!trimmed && !error
  useEffect(() => {
    const timer = setTimeout(() => setQuotedAmount(trimmed), 300)
    return () => clearTimeout(timer)
  }, [trimmed])
  const quote = useQuery({
    queryKey: [
      'payment-quote',
      owner,
      quotedAmount,
      method,
      config.simulation,
      config.rechargeMultiplier,
      config.feeRate,
      config.tiers,
      config.userOffers,
    ],
    queryFn: ({ signal }) =>
      payments.quote({ amount: quotedAmount, method }, signal),
    enabled: !!method && valid && trimmed === quotedAmount && !intent,
    retry: false,
  })
  const calculating =
    !intent && valid && (trimmed !== quotedAmount || quote.isFetching)
  const current =
    valid && trimmed === quotedAmount && !quote.isError ? quote.data : undefined
  const simulation = config.simulation || !!current?.simulation
  const disabled = locked || calculating || !current || !method
  return (
    <form
      id='balance-payment'
      className='grid min-w-0 gap-4 max-md:pb-[calc(5rem+env(safe-area-inset-bottom))] @3xl/recharge:grid-cols-[minmax(0,1.62fr)_minmax(18rem,1fr)] @5xl/recharge:gap-5'
      onSubmit={(e) => {
        e.preventDefault()
        if (disabled) return
        if (!checkout.canCheckout(current.mobileRedirect)) return
        if (simulation) {
          checkout.startPreview({ method, totalCny: current.totalCny }, current.mobileRedirect)
          return
        }
        void submitIntent({
          amount: trimmed,
          method,
          idempotencyKey: crypto.randomUUID(),
          mobile: checkout.mobileBrowser(),
        })
      }}
    >
      <Card className='min-w-0 gap-5 p-4 sm:gap-6 sm:p-6'>
        <fieldset className='min-w-0 space-y-4' disabled={locked}>
          <legend className='flex w-full flex-wrap items-baseline justify-between gap-1 font-semibold'>
            {tr('chooseAmount')}
            <span className='text-xs font-normal text-muted-foreground'>
              {range}
            </span>
          </legend>
          {!!tiers.length && (
            <div className='grid grid-cols-3 gap-2 sm:gap-3'>
              {tiers.map((tier) => {
                const selected =
                  valid && Number(tier.amount) === Number(trimmed)
                return (
                  <Button
                    key={tier.amount}
                    type='button'
                    variant='outline'
                    aria-pressed={selected}
                    aria-label={`¥${tier.amount} · +${tier.percent}%`}
                    className='relative h-auto min-h-18 min-w-0 flex-col gap-1 px-1 py-3 whitespace-normal shadow-none aria-pressed:border-foreground aria-pressed:bg-muted/50 aria-pressed:ring-1 aria-pressed:ring-foreground sm:min-h-21'
                    onClick={() => {
                      setAmount(tier.amount)
                      setTouched(false)
                    }}
                  >
                    {selected && (
                      <CircleCheck
                        aria-hidden
                        className='absolute top-1 right-1 size-3.5 fill-foreground text-background sm:top-2 sm:right-2 sm:size-4'
                      />
                    )}
                    <span className='text-base font-semibold wrap-anywhere tabular-nums sm:text-xl'>
                      ¥{tier.amount}
                    </span>
                    {Number(tier.percent) > 0 ? (
                      <span className='text-xs text-emerald-700 dark:text-emerald-400'>
                        {t('userRecharge.bonusRate', { percent: tier.percent })}
                      </span>
                    ) : (
                      <span className='text-xs text-muted-foreground'>
                        {tr('baseTier')}
                      </span>
                    )}
                  </Button>
                )
              })}
            </div>
          )}
          <FieldLayout
            id='recharge-amount'
            label={
              <>
                {tr('customAmount')}
                <span className='sr-only'> · CNY</span>
              </>
            }
            error={touched ? error : null}
          >
            <div className='relative'>
              <span className='pointer-events-none absolute inset-y-0 start-3 flex items-center text-sm text-muted-foreground'>
                ¥
              </span>
              <Input
                id='recharge-amount'
                value={amount}
                onChange={(e) => setAmount(e.target.value)}
                onBlur={() => setTouched(true)}
                aria-invalid={!!(touched && error)}
                aria-describedby={
                  touched && error ? 'recharge-amount-error' : undefined
                }
                className='h-11 ps-8 pe-14 text-base tabular-nums'
                inputMode='decimal'
                maxLength={12}
                required
              />
              <span className='pointer-events-none absolute inset-y-0 end-3 flex items-center text-xs text-muted-foreground'>
                CNY
              </span>
            </div>
          </FieldLayout>
        </fieldset>
        <div className='mt-auto border-t pt-4 sm:pt-5'>
          <PaymentMethods
            methods={methods}
            selected={method}
            onSelect={setPreferred}
            disabled={locked}
          />
        </div>
        {valid && quote.isError && trimmed === quotedAmount && (
          <QueryState
            error={quote.error}
            retry={quote.refetch}
            busy={quote.isFetching}
          />
        )}
      </Card>
      <BalanceCheckout
        method={method}
        simulation={simulation}
        quote={current}
        calculating={calculating}
        disabled={disabled}
      />
    </form>
  )
}
