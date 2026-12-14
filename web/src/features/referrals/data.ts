import type { LedgerRow } from '@/api/contracts/engagement'

export type { LedgerRow, Person } from '@/api/contracts/engagement'
export type RecordKind = 'invitations' | 'rebates' | 'withdrawals'

export type ManagementReferralDetail = {
  rate: string
  summary: {
    code: string
    available: string
    total: string
    invited: number
    rewarded: number
  }
}
export const ledgers: Record<RecordKind, LedgerRow[]> = {
  invitations: [],
  rebates: [],
  withdrawals: [],
}
