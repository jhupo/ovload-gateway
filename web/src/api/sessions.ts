import { apiRequest } from './client'

export type CustomerSession = {
  id: string
  current: boolean
  created_at: string
  last_seen_at: string
  expires_at: string
}

export const customerSessions = {
  list: (signal?: AbortSignal) =>
    apiRequest<CustomerSession[]>('customer', '/sessions', { signal }).then(({ data }) => data),
  revoke: (id: string) =>
    apiRequest<void>('customer', `/sessions/${encodeURIComponent(id)}`, { method: 'DELETE' }),
}
