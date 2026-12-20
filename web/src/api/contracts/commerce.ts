import { z } from 'zod'

export const orderStatusSchema = z.enum(['paid', 'pending', 'cancelled', 'refunded', 'expired', 'failed'])
export type OrderStatus = z.infer<typeof orderStatusSchema>

const order = z.object({
  id: z.string(),
  displayId: z.number().int().positive(),
  number: z.string(),
  user: z.string(),
  email: z.string(),
  type: z.enum(['balance', 'plan']),
  plan: z.string(),
  credited: z.number(),
  paid: z.number(),
  fee: z.number().optional(),
  currency: z.enum(['USD', 'CNY']).optional(),
  subscriptionId: z.string().optional(),
  subscriptionDisplayId: z.number().int().positive().nullish(),
  method: z.enum(['alipay', 'wechat', 'wallet']),
  status: orderStatusSchema,
  created: z.iso.datetime({ offset: true }),
  settled: z.iso.datetime({ offset: true }).nullable(),
})
export type Order = z.infer<typeof order>

const codeType = z.enum(['balance', 'concurrency', 'subscription', 'invitation'])
export type CodeType = z.infer<typeof codeType>

const redemption = z.object({
  id: z.string(),
  user: z.string(),
  email: z.string(),
  at: z.iso.datetime({ offset: true }),
})
export type Redemption = z.infer<typeof redemption>

const redemptionCode = z.object({
  id: z.string(),
  revision: z.number().int().optional(),
  code: z.string(),
  type: codeType,
  value: z.number(),
  planName: z.string(),
  maxUses: z.number(),
  perUser: z.number(),
  disabled: z.boolean(),
  expiresAt: z.iso.datetime({ offset: true }).nullable(),
  createdAt: z.iso.datetime({ offset: true }),
  notes: z.string(),
  used: z.number().optional(),
  history: z.array(redemption),
})
export type RedemptionCode = z.infer<typeof redemptionCode>

const planDocument = z.object({
  name: z.string(),
  originalPriceCents: z.number(),
  weeklyCents: z.number(),
  unlimited: z.object({ daily: z.boolean(), weekly: z.boolean(), monthly: z.boolean() }),
  sort: z.number(),
  currencyLabel: z.string(),
  features: z.string(),
  priceCents: z.number(),
  days: z.number(),
  dailyCents: z.number(),
  monthlyCents: z.number(),
  resetTime: z.string(),
  timezone: z.enum(['Asia/Shanghai', 'UTC']),
  description: z.string(),
  notes: z.string(),
  saleEndsAt: z.iso.datetime({ offset: true }).nullish(),
  published: z.boolean(),
})
export const planSchema = planDocument.extend({
  id: z.string(),
  revision: z.number().int().optional(),
  subscriberCount: z.number().int().optional(),
})
export type Plan = z.infer<typeof planSchema>

const subscription = z.object({
  id: z.string(),
  displayId: z.number().int().positive(),
  revision: z.number().int().optional(),
  userId: z.string(),
  plan: planSchema,
  start: z.iso.datetime({ offset: true }),
  end: z.iso.datetime({ offset: true }),
  weeklyUsed: z.number().optional(),
  dailyUsed: z.number(),
  monthlyUsed: z.number(),
  revoked: z.boolean(),
  notes: z.string(),
})
export type Subscription = z.infer<typeof subscription>

const commerceUser = z.object({
  id: z.string(),
  username: z.string(),
  email: z.string(),
  status: z.string(),
})

const redeemed = z.object({
  id: z.string(),
  code: z.string(),
  type: codeType,
  value: z.number(),
  planName: z.string(),
  at: z.iso.datetime({ offset: true }),
})

const page = z.object({ total: z.number().int().nonnegative() })
const plans = z.array(planSchema)
const records = z.array(subscription)
const users = z.array(commerceUser)
const pages = {
  orders: page.extend({ orders: z.array(order) }),
  plans: page.extend({ plans, records, users }),
  subscriptions: page.extend({ plans, records, users }),
  subscribers: page.extend({ records, users }),
  records: page.extend({ records }),
  users: page.extend({ users }),
  codes: page.extend({ codes: z.array(redemptionCode) }),
  'code-history': page.extend({ history: z.array(redemption) }),
  redemptions: page.extend({ redemptions: z.array(redeemed) }),
}

export type CommerceScope = keyof typeof pages
export type CommercePage<S extends CommerceScope> = z.infer<(typeof pages)[S]>
export type CommercePageCollections = {
  [S in CommerceScope]: Omit<CommercePage<S>, 'total'>
}
export const commercePageSchemas: { [S in CommerceScope]: z.ZodType<CommercePage<S>> } = pages
export const commercePlansSchema = z.object({ plans })

type ExistingRecord = { id: string; revision: number }
type PlanDocument = z.infer<typeof planDocument>

export type CommerceCommand =
  | { action: 'save_plan'; id: null; revision: null; document: PlanDocument }
  | ({ action: 'save_plan'; document: PlanDocument } & ExistingRecord)
  | ({ action: 'delete_plan' | 'reset_quota' | 'revoke' | 'delete_code' } & ExistingRecord)
  | { action: 'assign'; user_id: string; plan_id: string; notes: string }
  | ({ action: 'adjust'; ends_at: string; notes: string } & ExistingRecord)
  | {
      action: 'generate'
      kind: CodeType
      value: number
      plan_id: string | null
      count: number
      max_uses: number
      per_user: number
      expires_at: string | null
      notes: string
    }
  | ({ action: 'update_code'; disabled: boolean } & ExistingRecord)
  | { action: 'redeem'; code: string }
