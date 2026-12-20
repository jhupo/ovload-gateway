import type { OrderStatus } from '@/api/contracts/commerce'

export type PersonalOrder = {
  id: string
  number: string
  type: 'balance' | 'plan'
  plan: string | null
  amountCents: number
  feeCents: number
  creditCents: number | null
  currency?: 'USD' | 'CNY'
  method: 'alipay' | 'wechat' | 'wallet'
  status: OrderStatus
  createdAt: string
  paidAt: string | null
  subscriptionId: string | null
  subscriptionDisplayId: number | null
}
