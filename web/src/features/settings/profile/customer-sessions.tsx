import { useState } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { apiRequest } from '@/api/client'
import { useIdentitySession } from '@/stores/identity-session'
import { Button } from '@/components/ui/button'
import { ConfirmDialog } from '@/components/confirm-dialog'

type Session = { id: string; current: boolean; created_at: string; last_seen_at: string; expires_at: string }

export function CustomerSessions() {
  const { t, i18n } = useTranslation()
  const owner = useIdentitySession(s => s.session?.id)
  const [selected, setSelected] = useState<Session | null>(null)
  const sessions = useQuery({
    queryKey: ['customer-sessions', owner],
    enabled: !!owner,
    queryFn: ({ signal }) => apiRequest<Session[]>('customer', '/sessions', { signal }).then(r => r.data),
  })
  const revoke = useMutation({
    mutationFn: (id: string) => apiRequest('customer', '/sessions/' + encodeURIComponent(id), { method: 'DELETE' }),
    onSuccess: async () => { setSelected(null); await sessions.refetch() },
  })
  const date = (text: string) => new Date(text).toLocaleString(i18n.language)
  return (
    <section className='mt-6 space-y-3 border-t pt-5'>
      <h2 className='font-semibold'>{t('customerAccess.sessions')}</h2>
      {sessions.isPending && <p role='status'>{t('common.loading')}</p>}
      {sessions.error && <Button variant='outline' onClick={() => void sessions.refetch()}>{t('identity.retry')}</Button>}
      {sessions.data?.map(session => <div key={session.id} className='flex flex-wrap items-center justify-between gap-2 border-b pb-3'>
        <div>
          <p>{t(session.current ? 'customerAccess.current' : 'customerAccess.other')} · {date(session.created_at)}</p>
          <small>{t('customerAccess.seen')} · {date(session.last_seen_at)}</small>
        </div>
        {!session.current && <Button variant='outline' onClick={() => { revoke.reset(); setSelected(session) }}>{t('customerAccess.revoke')}</Button>}
      </div>)}
      <ConfirmDialog open={!!selected} onOpenChange={open => { if (!open && !revoke.isPending) setSelected(null) }}
        title={t('customerAccess.confirm')} desc={revoke.error?.message ?? (selected ? date(selected.created_at) : '')}
        confirmText={t('customerAccess.revoke')} isLoading={revoke.isPending} destructive
        handleConfirm={() => { if (selected) revoke.mutate(selected.id) }} />
    </section>
  )
}
