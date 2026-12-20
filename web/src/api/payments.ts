import { z } from 'zod'
import { apiRequest } from './client'

const method = z.enum(['alipay', 'wechat'])
export type RechargeMethod = z.infer<typeof method>

const totals = z.object({
  amountCny: z.string(),
  feeCny: z.string(),
  totalCny: z.string(),
})
const planQuote = totals.extend({
  simulation: z.boolean().default(false),
  mobileRedirect: z.boolean().default(false),
  settingsRevision: z.number().int(),
  subscriptionRate: z.string(),
})
const quote = totals.extend({
  simulation: z.boolean().default(false),
  mobileRedirect: z.boolean().default(false),
  creditUsd: z.string(),
  bonusPercent: z.string(),
  bonusUsd: z.string(),
})
export type PaymentQuote = z.infer<typeof quote>

const order = totals.extend({
  planName: z.string().nullable(),
  creditUsd: z.string(),
  id: z.uuid(),
  displayId: z.number().int().positive(),
  number: z.string(),
  method,
  status: z.enum(['pending', 'paid', 'cancelled', 'expired', 'failed']),
  checkout: z
    .object({
      mode: z.enum(['qrcode', 'redirect']),
      url: z.string(),
      validUntil: z.number().int().optional(),
    })
    .nullable(),
  createdAt: z.iso.datetime({ offset: true }),
  expiresAt: z.iso.datetime({ offset: true }),
  paidAt: z.iso.datetime({ offset: true }).nullable(),
})

export function checkoutLink(payment: z.infer<typeof order>) {
  const { checkout, method, status } = payment
  if (!checkout || status !== 'pending') return
  if (checkout.mode === 'qrcode' && method === 'wechat') {
    return checkout.url.startsWith('weixin://wxpay/bizpayurl?')
      ? checkout.url
      : undefined
  }
  if (!URL.canParse(checkout.url)) return
  const url = new URL(checkout.url)
  if (url.protocol !== 'https:' || url.username || url.password) return
  if (checkout.mode === 'redirect') {
    if (method === 'wechat') {
      if (url.origin !== 'https://wx.tenpay.com') return
    } else if (
      ![
        'https://openapi.alipay.com',
        'https://openapi-sandbox.dl.alipaydev.com',
      ].includes(url.origin)
    )
      return
  }
  return checkout.url
}

const offer = z.object({ amount: z.string(), percent: z.string() })
const config = z.object({
  simulation: z.boolean().default(false),
  methods: z.array(method),
  enabled: z.boolean(),
  subscriptionEnabled: z.boolean(),
  minAmount: z.string(),
  maxAmount: z.string(),
  dailyLimit: z.string(),
  rechargeMultiplier: z.string(),
  feeRate: z.string(),
  tiers: z.array(offer),
  userOffers: z.array(offer),
})

export type PaymentConfig = z.infer<typeof config>

export const paymentAmount = z
  .string()
  .regex(/^\d{1,9}(\.\d{1,2})?$/)
  .refine((amount) => Number(amount) > 0)
const checkout = z.object({
  method,
  idempotencyKey: z.uuid(),
  mobile: z.boolean(),
})
const balanceIntent = checkout.extend({ amount: paymentAmount })
const planIntent = checkout.extend({
  planId: z.uuid(),
  revision: z.number().int(),
  settingsRevision: z.number().int(),
})
export const paymentIntent = z.union([planIntent, balanceIntent])
export type PaymentIntent = z.infer<typeof paymentIntent>
type PlanRequest = Pick<
  z.infer<typeof planIntent>,
  'planId' | 'revision' | 'method'
>

type PaymentCommand =
  | { action: 'quote'; amount: string; method: RechargeMethod }
  | ({ action: 'quotePlan' } & PlanRequest)
  | ({ action: 'create' } & z.infer<typeof balanceIntent>)
  | ({ action: 'createPlan' } & z.infer<typeof planIntent>)
  | { action: 'get' | 'cancel' | 'refresh'; id: string }

async function command<T>(
  schema: z.ZodType<T>,
  body: PaymentCommand,
  signal?: AbortSignal
): Promise<T> {
  const { data } = await apiRequest<unknown>('customer', '/payments', {
    method: 'POST',
    body,
    signal,
  })
  return schema.parse(data)
}

export const payments = {
  config: async (signal?: AbortSignal) => {
    const { data } = await apiRequest<unknown>('customer', '/payments/config', {
      signal,
    })
    return config.parse(data)
  },
  quote: (
    input: { amount: string; method: RechargeMethod },
    signal?: AbortSignal
  ) => command(quote, { action: 'quote', ...input }, signal),
  quotePlan: (input: PlanRequest, signal?: AbortSignal) =>
    command(planQuote, { action: 'quotePlan', ...input }, signal),
  create: (intent: PaymentIntent) =>
    'planId' in intent
      ? command(order, { action: 'createPlan', ...intent })
      : command(order, { action: 'create', ...intent }),
  order: (
    action: 'get' | 'cancel' | 'refresh',
    id: string,
    signal?: AbortSignal
  ) => command(order, { action, id }, signal),
}
