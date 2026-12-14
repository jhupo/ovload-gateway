import { useQuery } from '@tanstack/react-query'
import { apiRequest } from '@/api/client'
import { allows, useIdentitySession } from '@/stores/identity-session'

export type Audience =
  | { kind: 'all' }
  | { kind: 'groups' | 'users'; ids: string[] }
export type MailDraft = { subject: string; body: string; audience: Audience }
export type Campaign = {
  id: string
  subject: string
  scope: Audience['kind']
  scheduled_at: string
  sent: number
  total: number
  failed: number
  skipped: number
  status: 'scheduled' | 'sending' | 'failed' | 'completed' | 'cancelled'
}
export type Delivery = {
  id: string
  email: string
  status: string
  attempts: number
  failure: string | null
}
export type Page<T> = { items: T[]; total: number }
export type Detail = MailDraft & Page<Delivery>
export type Recipient = { id: string; name: string; email: string }

export function canSendMail() {
  return allows('security.settings.manage') && allows('identity.users.read')
}

export async function mailRequest<T>(
  command: Record<string, unknown>,
  signal?: AbortSignal
) {
  return (
    await apiRequest<T>('management', '/engagement', {
      method: 'POST',
      body: { op: 'mail', command },
      signal,
    })
  ).data
}

export function useMailQuery<T>(
  command: Record<string, unknown>,
  enabled = true,
  interval: number | false = false
) {
  const owner = useIdentitySession((s) => s.session?.id)
  return useQuery({
    queryKey: ['mail-campaigns', owner, command],
    queryFn: ({ signal }) => mailRequest<T>(command, signal),
    enabled: !!owner && enabled && canSendMail(),
    refetchInterval: interval,
    retry: false,
    gcTime: 0,
  })
}

export function useRecipientCount(audience: Audience, enabled = true) {
  return useMailQuery<{ total: number; available: boolean }>(
    { action: 'count', audience },
    enabled && (audience.kind === 'all' || audience.ids.length > 0)
  )
}
