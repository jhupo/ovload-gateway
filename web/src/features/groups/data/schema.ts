import { platformIds } from '@/lib/upstream-platforms'

export const platformValues = ['all', ...platformIds] as const
export const visibilityValues = ['public', 'private'] as const
export const statusValues = ['active', 'disabled'] as const

type GroupAccount = {
  id: string
  status: 'available' | 'limited' | 'disabled'
  concurrency: number
  inUse: number
}

export function accountSummary(accounts: GroupAccount[]) {
  return accounts.reduce(
    (summary, account) => ({
      available: summary.available + Number(account.status === 'available'),
      limited: summary.limited + Number(account.status === 'limited'),
      total: summary.total + 1,
      capacity:
        summary.capacity +
        (account.status === 'available' ? account.concurrency : 0),
      used: summary.used + account.inUse,
    }),
    { available: 0, limited: 0, total: 0, capacity: 0, used: 0 }
  )
}
