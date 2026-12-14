import { useCallback, useEffect, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useLocation, useNavigate, useRouter } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { commercePageKey } from '@/api/commerce'
import { ApiError } from '@/api/errors'
import {
  checkoutLink,
  paymentIntent,
  payments,
  type PaymentIntent,
  type RechargeMethod,
} from '@/api/payments'
import { useIdentitySession } from '@/stores/identity-session'

function mobileBrowser() {
  return (
    window.matchMedia('(width < 768px)').matches ||
    /Android|iPhone|iPod/i.test(navigator.userAgent)
  )
}

function readIntent(owner: string | undefined): PaymentIntent | null {
  if (!owner) return null
  try {
    const raw = sessionStorage.getItem('ovload.payment-intent.' + owner)
    if (!raw) return null
    const parsed = paymentIntent.safeParse(JSON.parse(raw))
    return parsed.success ? parsed.data : null
  } catch {
    return null
  }
}

function clearActiveOrder(owner: string | undefined, orderId: string) {
  if (!owner) return
  try {
    const key = 'ovload.payment-order.' + owner
    if (sessionStorage.getItem(key) === orderId) sessionStorage.removeItem(key)
  } catch {
    // The terminal order remains available in order history.
  }
}

export function usePaymentOrder() {
  const { t } = useTranslation()
  const tr = (key: string) => t(`userRecharge.${key}`)
  const owner = useIdentitySession((s) => s.session?.id)
  const client = useQueryClient()
  const refreshOrders = useCallback(() => {
    void client.invalidateQueries({
      queryKey: commercePageKey('customer', owner, 'orders'),
    })
  }, [client, owner])
  const [intent, setIntent] = useState(() => readIntent(owner))
  const navigate = useNavigate()
  const router = useRouter()
  const previewPage = useLocation({
    select: (location) => location.hash === 'payment-preview',
  })
  type Preview = { method: RechargeMethod; totalCny: string; planName?: string }
  const [previewData, setPreviewData] = useState<
    (Preview & { redirect: boolean }) | null
  >(null)
  const preview = previewData?.redirect && !previewPage ? null : previewData
  useEffect(() => {
    if (previewPage && !previewData) {
      void navigate({ hash: '', replace: true, resetScroll: false })
    }
  }, [navigate, previewData, previewPage])
  const inWechat = /MicroMessenger/i.test(navigator.userAgent)
  function canCheckout(mobileRedirect: boolean) {
    if (!mobileRedirect || !mobileBrowser() || !inWechat) return true
    toast.info(tr('paymentBrowser'))
    return false
  }
  function startPreview(data: Preview, mobileRedirect: boolean) {
    const redirect = mobileBrowser() && mobileRedirect
    setPreviewData({ ...data, redirect })
    if (redirect)
      void navigate({
        to: '/user/recharge',
        hash: 'payment-preview',
        resetScroll: false,
      })
  }
  function closePreview() {
    if (preview?.redirect) router.history.back()
    else setPreviewData(null)
  }
  const [pending, setPending] = useState(false)
  const [active, setActive] = useState<string | null>(() => {
    try {
      return sessionStorage.getItem('ovload.payment-order.' + owner)
    } catch {
      return null
    }
  })
  const onCheckout = useLocation({
    select: (location) =>
      location.pathname.replace(/\/$/, '') === '/user/recharge',
  })
  const [show, setShow] = useState(!!active && onCheckout)
  function resume(id: string) {
    try {
      sessionStorage.setItem('ovload.payment-order.' + owner, id)
    } catch {
      // The order can still be opened in this tab.
    }
    setActive(id)
    setShow(true)
  }
  const creating = useRef(false)
  const orderKey = ['payment-order', owner, active]
  const order = useQuery({
    queryKey: orderKey,
    queryFn: ({ signal }) => {
      if (!active) throw new Error('A payment order is required')
      return payments.order('get', active, signal)
    },
    enabled: !!active,
    refetchInterval: (q) => (q.state.data?.status === 'pending' ? 3000 : false),
    retry: false,
  })
  useEffect(() => {
    if (!order.data || order.data.status === 'pending') return
    clearActiveOrder(owner, order.data.id)
    refreshOrders()
    if (order.data.status === 'paid') {
      if (order.data.planName !== null) {
        for (const scope of ['subscriptions', 'records', 'plans'] as const) {
          void client.invalidateQueries({
            queryKey: commercePageKey('customer', owner, scope),
          })
        }
      } else {
        void client.invalidateQueries({ queryKey: ['customer-wallet', owner] })
      }
    }
  }, [order.data, client, owner, refreshOrders])
  async function submitIntent(submission: PaymentIntent) {
    if (!owner || pending || creating.current) return
    const outstanding = readIntent(owner)
    if (
      outstanding &&
      outstanding.idempotencyKey !== submission.idempotencyKey
    ) {
      setIntent(outstanding)
      return
    }
    const intentKey = 'ovload.payment-intent.' + owner
    creating.current = true
    setPending(true)
    try {
      try {
        sessionStorage.setItem(intentKey, JSON.stringify(submission))
      } catch {
        toast.error(tr('persistIntentFailed'))
        return
      }
      setIntent(submission)
      const result = await payments.create(submission)
      if (useIdentitySession.getState().session?.id !== owner) return
      const outstanding = readIntent(owner)
      if (
        outstanding &&
        outstanding.idempotencyKey !== submission.idempotencyKey
      )
        return
      setActive(result.id)
      let persisted = false
      try {
        sessionStorage.setItem('ovload.payment-order.' + owner, result.id)
        sessionStorage.removeItem(intentKey)
        persisted = true
        setIntent(null)
      } catch {
        toast.error(tr('persistIntentFailed'))
      }
      client.setQueryData(['payment-order', owner, result.id], result)
      setShow(true)
      refreshOrders()
      // Only a user-initiated checkout can navigate. Restoring a pending order never reopens the wallet.
      if (
        persisted &&
        submission.mobile &&
        mobileBrowser() &&
        !inWechat &&
        result.checkout?.mode === 'redirect' &&
        router.state.location.pathname === '/user/recharge'
      ) {
        const url = checkoutLink(result)
        if (
          url &&
          (!result.checkout.validUntil ||
            result.checkout.validUntil * 1000 > Date.now())
        ) {
          const link = document.createElement('a')
          link.href = url
          link.referrerPolicy =
            result.method === 'wechat' ? 'origin' : 'no-referrer'
          link.click()
        }
      }
      return result
    } catch (error) {
      if (useIdentitySession.getState().session?.id !== owner) return
      if (
        readIntent(owner)?.idempotencyKey === submission.idempotencyKey &&
        error instanceof ApiError &&
        [
          'identity.invalid_input',
          'identity.conflict',
          'identity.rate_limited',
        ].includes(error.code)
      ) {
        try {
          sessionStorage.removeItem(intentKey)
          setIntent(null)
        } catch {
          toast.error(tr('persistIntentFailed'))
        }
      }
      if (
        'planId' in submission &&
        error instanceof ApiError &&
        error.code === 'identity.conflict'
      ) {
        void client.invalidateQueries({
          queryKey: commercePageKey('customer', owner, 'plans'),
        })
        void client.invalidateQueries({ queryKey: ['payment-config', owner] })
        toast.error(tr('selectAgain'))
      } else if (!readIntent(owner)) {
        toast.error(error instanceof Error ? error.message : t('auth.error'))
      }
    } finally {
      creating.current = false
      setPending(false)
    }
  }
  async function updateOrder(action: 'cancel' | 'refresh') {
    if (!active || pending) return
    if (action === 'refresh') {
      if (order.isFetching) return
      if (order.data?.method !== 'wechat' || order.data.status !== 'pending') {
        await order.refetch()
        return
      }
    }
    setPending(true)
    try {
      const result = await payments.order(action, active)
      await client.cancelQueries({ queryKey: orderKey, exact: true })
      if (useIdentitySession.getState().session?.id !== owner) return
      client.setQueryData(orderKey, result)
    } catch (error) {
      if (useIdentitySession.getState().session?.id === owner)
        toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setPending(false)
    }
  }
  return {
    intent,
    pending,
    submitIntent,
    active,
    order,
    cancel: () => updateOrder('cancel'),
    refresh: () => updateOrder('refresh'),
    preview,
    canCheckout,
    startPreview,
    closePreview,
    inWechat,
    mobileBrowser,
    show: show && onCheckout,
    resume,
    setShow,
  }
}

export type PaymentOrderState = ReturnType<typeof usePaymentOrder>
