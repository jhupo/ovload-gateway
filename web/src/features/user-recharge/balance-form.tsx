import { useEffect, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { QRCodeSVG } from 'qrcode.react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { payments, type PaymentOrder, type PaymentQuote, type RechargeMethod } from '@/api/payments'
import { useIdentitySession } from '@/stores/identity-session'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
  DialogFooter,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { RequestErrorToast } from '@/components/request-error-toast'
import { BalanceCheckout } from './balance-checkout'
import { PaymentMethods } from './payment-methods'

const AMOUNT_PATTERN = /^\d{1,9}(\.\d{1,2})?$/

function validateAmount(raw: string, isEn: boolean): string | null {
  const trimmed = raw.trim()
  if (!trimmed) return null
  if (/^\d+\.\d{3,}$/.test(trimmed)) {
    return isEn ? 'Up to 2 decimal places allowed.' : '金额最多保留两位小数'
  }
  if (!AMOUNT_PATTERN.test(trimmed) || Number(trimmed) <= 0) {
    return isEn
      ? 'Enter a valid amount (up to 2 decimal places).'
      : '请输入有效的充值金额（最多两位小数）'
  }
  return null
}

export function BalanceForm({ balanceUsd }: { balanceUsd?: string }) {
  const { t, i18n } = useTranslation()
  const isEn = i18n.language.toLowerCase().startsWith('en')
  const tr = (key: string) => t(`userRecharge.${key}`)
  const owner = useIdentitySession((s) => s.session?.id)
  const client = useQueryClient()
  const [amount, setAmount] = useState('')
  const [amountTouched, setAmountTouched] = useState(false)
  const [quotedAmount, setQuotedAmount] = useState('')
  const [pending, setPending] = useState(false)
  const [active, setActive] = useState<string | null>(() => {
    try {
      return sessionStorage.getItem('ovload.payment-order.' + owner)
    } catch {
      return null
    }
  })
  const [show, setShow] = useState(!!active)
  const key = useRef({ amount: '', id: crypto.randomUUID() })
  const config = useQuery({
    queryKey: ['payment-config', owner],
    queryFn: ({ signal }) => payments.config(signal),
  })
  const [preferred, setPreferred] = useState<RechargeMethod>()
  const methods = config.data?.methods ?? []
  const method = preferred && methods.includes(preferred) ? preferred : methods[0]
  const trimmedAmount = amount.trim()
  const amountValidationError = validateAmount(amount, isEn)
  const showAmountError = amountTouched && amountValidationError !== null
  const isAmountValid = trimmedAmount !== '' && amountValidationError === null
  useEffect(() => {
    const timer = setTimeout(() => setQuotedAmount(amount.trim()), 300)
    return () => clearTimeout(timer)
  }, [amount])
  const quote = useQuery({
    queryKey: ['payment-quote', owner, quotedAmount, method],
    queryFn: ({ signal }) =>
      payments.command<PaymentQuote>(
        { action: 'quote', amount: quotedAmount, method },
        signal
      ),
    enabled: !!config.data?.enabled && AMOUNT_PATTERN.test(quotedAmount) && Number(quotedAmount) > 0,
    retry: false,
  })
  const isCalculatingQuote =
    !!config.data?.enabled &&
    isAmountValid &&
    (trimmedAmount !== quotedAmount || quote.isFetching)
  const order = useQuery({
    queryKey: ['payment-order', owner, active],
    queryFn: ({ signal }) =>
      payments.command<PaymentOrder>({ action: 'get', id: active }, signal),
    enabled: !!active,
    refetchInterval: (q) => (q.state.data?.status === 'pending' ? 3000 : false),
    retry: false,
  })
  useEffect(() => {
    if (order.data && order.data.status !== 'pending') {
      key.current = { amount: '', id: crypto.randomUUID() }
    }
    if (order.data?.status === 'paid') {
      void client.invalidateQueries({ queryKey: ['customer-wallet', owner] })
      void client.invalidateQueries({ queryKey: ['payment-orders', owner] })
    }
  }, [order.data, client, owner])
  async function create() {
    if (!method || pending || !quote.data || trimmedAmount !== quotedAmount) return
    const intent = method + ':' + trimmedAmount
    if (key.current.amount !== intent)
      key.current = { amount: intent, id: crypto.randomUUID() }
    setPending(true)
    try {
      const result = await payments.command<PaymentOrder>({
        action: 'create',
        method,
        amount: trimmedAmount,
        idempotencyKey: key.current.id,
        mobile: window.matchMedia('(max-width: 767px)').matches,
      })
      if (useIdentitySession.getState().session?.id !== owner) return
      setActive(result.id)
      try {
        sessionStorage.setItem('ovload.payment-order.' + owner, result.id)
      } catch {
        /* The server retains the order. */
      }
      client.setQueryData(['payment-order', owner, result.id], result)
      setShow(true)
      void client.invalidateQueries({ queryKey: ['payment-orders', owner] })
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setPending(false)
    }
  }
  async function cancel() {
    if (!active) return
    setPending(true)
    try {
      const result = await payments.command<PaymentOrder>({
        action: 'cancel',
        id: active,
      })
      client.setQueryData(['payment-order', owner, active], result)
      void client.invalidateQueries({ queryKey: ['payment-orders', owner] })
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setPending(false)
    }
  }
  const current = order.data
  const url = current?.checkout?.url
  const wechat = current?.method === 'wechat'
  const validUrl = url?.startsWith(wechat ? 'weixin://wxpay/bizpayurl' : 'https://') ? url : undefined
  async function refresh() {
    if (!wechat || !active) { await order.refetch(); return }
    setPending(true)
    try {
      const result = await payments.command<PaymentOrder>({ action: 'refresh', id: active })
      client.setQueryData(['payment-order', owner, active], result)
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setPending(false)
    }
  }
  return (
    <>
      <form
        onSubmit={(e) => {
          e.preventDefault()
          void create()
        }}
        className='grid min-w-0 gap-4 @3xl/recharge:grid-cols-[minmax(0,7fr)_minmax(0,5fr)]'
      >
        <Card className='min-w-0 gap-6 self-start p-4 shadow-none sm:p-5'>
          <fieldset
            className='min-w-0 space-y-4'
            disabled={!config.data?.enabled || pending}
          >
            <legend className='text-base font-semibold'>
              {tr('chooseAmount')}
            </legend>
            <div className='flex flex-wrap gap-2'>
              {(config.data?.userOffers.length
                ? config.data.userOffers
                : (config.data?.tiers ?? [])
              ).map((tier) => (
                <Button
                  key={tier.amount}
                  type='button'
                  variant={amount === tier.amount ? 'default' : 'outline'}
                  onClick={() => {
                    setAmount(tier.amount)
                    setAmountTouched(false)
                  }}
                >
                  ¥{tier.amount} · +{tier.percent}%
                </Button>
              ))}
            </div>
            <div className='max-w-md space-y-2'>
              <Label htmlFor='recharge-amount'>
                {tr('customAmount')} · CNY
              </Label>
              <Input
                id='recharge-amount'
                value={amount}
                onChange={(e) => setAmount(e.target.value)}
                onBlur={() => setAmountTouched(true)}
                aria-invalid={showAmountError || undefined}
                aria-describedby={
                  showAmountError || isCalculatingQuote
                    ? 'recharge-amount-feedback'
                    : undefined
                }
                className='text-base sm:text-sm'
                inputMode='decimal'
                maxLength={12}
                required
              />
              {showAmountError ? (
                <p
                  id='recharge-amount-feedback'
                  role='alert'
                  className='text-xs text-destructive'
                >
                  {amountValidationError}
                </p>
              ) : isCalculatingQuote ? (
                <p
                  id='recharge-amount-feedback'
                  role='status'
                  aria-live='polite'
                  className='text-xs text-muted-foreground'
                >
                  {isEn ? 'Calculating amount…' : '正在计算金额…'}
                </p>
              ) : null}
            </div>
          </fieldset>
          {config.isError && (
            <div
              role='alert'
              className='flex flex-wrap items-center justify-between gap-3 rounded-lg border border-destructive/30 bg-destructive/5 px-4 py-3 text-sm'
            >
              <span className='text-destructive'>
                {isEn ? 'Unable to load recharge settings' : '无法加载充值配置'}
              </span>
              <Button
                type='button'
                size='sm'
                variant='outline'
                disabled={config.isFetching}
                onClick={() => void config.refetch()}
              >
                {t('common.retry', { defaultValue: isEn ? 'Retry' : '重试' })}
              </Button>
            </div>
          )}
          {config.isSuccess && !config.data.enabled && (
            <p role='status' className='text-sm text-muted-foreground'>
              {t('integrationSettings.paymentsDisabled')}
            </p>
          )}
          {(config.error || quote.error) && (
            <RequestErrorToast
              message={(config.error ?? quote.error)?.message}
            />
          )}
          <PaymentMethods methods={methods} selected={method} onSelect={setPreferred} disabled={pending} />
          {active && (
            <Button
              type='button'
              variant='outline'
              onClick={() => {
                setShow(true)
                void order.refetch()
              }}
            >
              {t('integrationSettings.currentOrder')}
            </Button>
          )}
        </Card>
        <BalanceCheckout
          balanceUsd={balanceUsd}
          method={method}
          quote={
            isAmountValid && trimmedAmount === quotedAmount
              ? quote.data
              : undefined
          }
          calculating={isCalculatingQuote}
          disabled={
            !method ||
            !isAmountValid ||
            !quote.data ||
            quote.isFetching ||
            trimmedAmount !== quotedAmount ||
            pending
          }
        />
      </form>
      <Dialog open={show} onOpenChange={setShow}>
        <DialogContent className='max-h-[90dvh] overflow-y-auto sm:max-w-md'>
          <DialogHeader>
            <DialogTitle>{tr('balanceRecharge')}</DialogTitle>
            <DialogDescription className='break-all'>
              {current?.id ?? active}
            </DialogDescription>
          </DialogHeader>
          {order.error && <RequestErrorToast message={order.error.message} />}
          {current && (
            <>
              <div className='flex items-center justify-between gap-3'>
                <strong className='text-xl tabular-nums'>
                  ¥{current.totalCny}
                </strong>
                <span>{t('integrationSettings.status.' + current.status)}</span>
              </div>
              {current.status === 'pending' && (
                <>
                  {current.checkout?.mode === 'qrcode' && validUrl && (
                    <div className='mx-auto flex aspect-square w-56 items-center justify-center rounded-md bg-white p-4'>
                      <QRCodeSVG
                        value={validUrl}
                        size={192}
                        title={tr(current.method ?? 'alipay')}
                      />
                    </div>
                  )}
                  {wechat && validUrl && <p className='text-center text-sm'>{t('paymentSettings.wechatScan')}</p>}
                  {!wechat && validUrl && (
                    <Button asChild>
                      <a
                        href={validUrl}
                        target='_blank'
                        rel='noopener noreferrer'
                      >
                        {tr('pay')}
                      </a>
                    </Button>
                  )}
                  <p className='text-xs text-muted-foreground'>
                    {t('integrationSettings.expiresAt')}{' '}
                    {new Date(current.expiresAt).toLocaleString()}
                  </p>
                </>
              )}
              <DialogFooter>
                {current.status === 'pending' && (
                  <Button
                    type='button'
                    variant='outline'
                    disabled={pending}
                    onClick={() => void cancel()}
                  >
                    {t('integrationSettings.cancelOrder')}
                  </Button>
                )}
                <Button
                  type='button'
                  variant='outline'
                  disabled={order.isFetching || pending}
                  onClick={() => void refresh()}
                >
                  {t('integrationSettings.refreshStatus')}
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>
    </>
  )
}
