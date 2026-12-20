import { useState } from 'react'
import { QRCodeSVG } from 'qrcode.react'
import { useTranslation } from 'react-i18next'
import { checkoutLink } from '@/api/payments'
import { useRecordFormat } from '@/hooks/use-record-format'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
  DialogFooter,
} from '@/components/ui/dialog'
import { QueryState } from '@/components/query-state'
import { RequestErrorToast } from '@/components/request-error-toast'
import { PaymentMethodIcon } from './payment-methods'
import type { PaymentOrderState } from './use-payment-order'

export function PaymentOrder({ checkout }: { checkout: PaymentOrderState }) {
  const { t, i18n } = useTranslation()
  const isEn = i18n.language.toLowerCase().startsWith('en')
  const tr = (key: string) => t(`userRecharge.${key}`)
  const { date } = useRecordFormat()
  const {
    intent,
    preview: activePreview,
    closePreview,
    inWechat,
    pending,
    submitIntent,
    active,
    order,
    cancel,
    refresh,
    show,
    setShow,
  } = checkout
  const open = !!activePreview || show
  const [preview, setPreview] = useState(activePreview)
  if (open && preview !== activePreview) setPreview(activePreview)
  const current = preview ? undefined : order.data
  const wechat = current?.method === 'wechat'
  const validUrl = current && checkoutLink(current)
  const redirect = current?.checkout?.mode === 'redirect'
  const expiredLink =
    !!current?.checkout?.validUntil &&
    current.checkout.validUntil * 1000 <= order.dataUpdatedAt
  return (
    <>
      {intent && !pending && (
        <RequestErrorToast
          warning
          message={
            'planId' in intent
              ? t('userRecharge.resumePlan', { method: tr(intent.method) })
              : t('userRecharge.resumeIntent', {
                  amount: intent.amount,
                  method: tr(intent.method),
                })
          }
          retryLabel={tr('retryIntent')}
          retry={() => submitIntent(intent)}
        />
      )}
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
      <Dialog
        open={open}
        onOpenChange={(next) => {
          if (!next && activePreview) closePreview()
          setShow(next)
        }}
      >
        <DialogContent
          showCloseButton={!preview?.redirect}
          fixedHeight={!preview}
          className={
            preview?.redirect
              ? 'h-dvh max-h-dvh max-w-full grid-rows-[auto_1fr_auto] rounded-none border-0 pt-[max(2rem,env(safe-area-inset-top))] pb-[max(1.5rem,env(safe-area-inset-bottom))] sm:max-w-full'
              : preview
                ? 'max-h-[90dvh] sm:max-w-md'
                : 'h-[min(90dvh,32rem)] justify-between sm:max-w-md'
          }
        >
          <DialogHeader>
            <DialogTitle className='wrap-anywhere'>
              {preview?.planName ?? current?.planName ?? tr('balanceRecharge')}
            </DialogTitle>
            <DialogDescription>
              {preview ? tr('simulation') : (
                <span className='font-mono text-xs whitespace-nowrap'>{current?.number}</span>
              )}
            </DialogDescription>
          </DialogHeader>
          {preview?.redirect && (
            <>
              <div className='flex flex-col items-center justify-center gap-5'>
                <div className='flex items-center gap-2 font-medium'>
                  <PaymentMethodIcon method={preview.method} />
                  {tr(preview.method)}
                </div>
                <strong className='text-4xl tracking-tight tabular-nums'>
                  ¥{preview.totalCny}
                </strong>
              </div>
              <Button className='h-12' onClick={closePreview}>
                {tr('returnToRecharge')}
              </Button>
            </>
          )}
          {preview && !preview.redirect && (
            <>
              <div className='flex items-center justify-between gap-3'>
                <strong className='text-xl tabular-nums'>
                  ¥{preview.totalCny}
                </strong>
                {tr(preview.method)}
              </div>
              <div className='mx-auto rounded-md bg-white p-4'>
                <QRCodeSVG
                  value={tr('simulation')}
                  size={192}
                  title={tr('previewPayment')}
                />
              </div>
              <DialogFooter>
                <Button onClick={closePreview}>{t('common.close')}</Button>
              </DialogFooter>
            </>
          )}
          {!preview && (order.isPending || order.isError) && (
            <QueryState
              error={order.error}
              busy={order.isFetching || pending}
              retry={order.refetch}
            />
          )}
          {current && (
            <>
              <div className='flex items-center justify-between gap-3'>
                <strong className='text-xl tabular-nums'>
                  ¥{current.totalCny}
                </strong>
                <span role='status'>
                  {t('integrationSettings.status.' + current.status)}
                </span>
              </div>
              {current.status === 'expired' && (
                <RequestErrorToast
                  warning
                  message={
                    current.planName
                      ? tr('planExpired')
                      : isEn
                        ? 'Create a new order to continue recharging.'
                        : '如需继续充值，请创建新订单。'
                  }
                />
              )}
              {current.status === 'pending' && !order.isError && (
                <>
                  {current.checkout?.mode === 'qrcode' && validUrl && (
                    <div className='mx-auto flex aspect-square w-56 shrink-0 items-center justify-center rounded-md bg-white p-4'>
                      <QRCodeSVG
                        value={validUrl}
                        size={192}
                        title={tr(current.method)}
                      />
                    </div>
                  )}
                  {wechat && !redirect && validUrl && (
                    <p className='text-center text-sm'>
                      {t('paymentSettings.wechatScan')}
                    </p>
                  )}
                  {redirect && (expiredLink || !validUrl) && (
                    <RequestErrorToast warning message={tr('linkExpired')} />
                  )}
                  {redirect && inWechat && !expiredLink && validUrl && (
                    <p className='text-center text-sm'>
                      {tr('paymentBrowser')}
                    </p>
                  )}
                  {(redirect || !wechat) &&
                    validUrl &&
                    !expiredLink &&
                    !(redirect && inWechat) && (
                      <Button asChild>
                        <a
                          href={validUrl}
                          target={checkout.mobileBrowser() ? '_self' : '_blank'}
                          rel='noopener'
                          referrerPolicy={wechat ? 'origin' : 'no-referrer'}
                        >
                          {tr('pay')}
                        </a>
                      </Button>
                    )}
                  <p className='text-xs text-muted-foreground'>
                    {t('integrationSettings.expiresAt')}{' '}
                    <time dateTime={current.expiresAt}>
                      {date(current.expiresAt)}
                    </time>
                  </p>
                </>
              )}
              {!order.isError && (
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
              )}
            </>
          )}
        </DialogContent>
      </Dialog>
    </>
  )
}
