import { z } from 'zod'

export type LotteryRound = {
  status?: 'drawn' | 'cancelled'
  id: number
  participants: number
  winners: number
  rewardCents: number
  drawnAt: string
}
export type LotteryWinner = { id: string; name: string; rewardCents: number }
export type Person = { id: string; name: string; email: string }
export type LedgerRow = {
  rate?: string
  status?: 'frozen' | 'released'
  id: string
  user: Person
  invitee?: Person
  at: string
  code: string
  amount: number
  credited: number
  paid: number
  balance: number
  available: number
  frozen: number
  total: number
}
const usd = z.string().regex(/^\d+(?:\.\d{1,10})?$/)
const timestamp = z.iso.datetime({ offset: true })
const cursor = z.object({ id: z.uuid(), createdAt: timestamp })
const cents = z.number().int().nonnegative()

export const referralSummarySchema = z.object({
  enabled: z.boolean(),
  rate: z.string(),
  freezeHours: z.string(),
  code: z.string(),
  available: usd,
  frozen: usd,
  total: usd,
  invited: z.number().int().nonnegative(),
})

export const referralRebateStatus = z.enum(['frozen', 'released'])

const historyPages = {
  invitations: z.object({
    kind: z.literal('invitations'),
    items: z.array(z.object({ id: z.uuid(), invitee: z.string(), registeredAt: timestamp })),
    nextCursor: cursor.nullable(),
  }),
  rebates: z.object({
    kind: z.literal('rebates'),
    items: z.array(z.object({
      id: z.uuid(), invitee: z.string(), purchaseCents: cents,
      rebateCents: cents, status: referralRebateStatus, createdAt: timestamp,
    })),
    nextCursor: cursor.nullable(),
  }),
  transfers: z.object({
    kind: z.literal('transfers'),
    items: z.array(z.object({ id: z.uuid(), amountCents: cents, createdAt: timestamp })),
    nextCursor: cursor.nullable(),
  }),
}

export const referralTransferReceipt = z.object({ id: z.uuid(), amountUsd: usd })
export type ReferralSummary = z.infer<typeof referralSummarySchema>
export const referralHistoryKind = z.enum(['invitations', 'rebates', 'transfers'])
export type ReferralHistoryKind = z.infer<typeof referralHistoryKind>
export type ReferralCursor = z.infer<typeof cursor>
export type ReferralRebateStatus = z.infer<typeof referralRebateStatus>
export type ReferralHistoryPage<K extends ReferralHistoryKind> = z.infer<(typeof historyPages)[K]>
export const referralHistorySchemas: {
  [K in ReferralHistoryKind]: z.ZodType<ReferralHistoryPage<K>>
} = historyPages
