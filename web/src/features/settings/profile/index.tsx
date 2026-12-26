import { useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { customerSessions, type CustomerSession } from '@/api/sessions'
import { useIdentitySession } from '@/stores/identity-session'
import { useEngagement } from '@/hooks/use-engagement'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { QueryState } from '@/components/query-state'
import { ContentSection } from '@/components/layout/content-section'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { ProfileForm } from './profile-form'

export function SettingsProfile() {
  const { t } = useTranslation()
  const owner = useIdentitySession((s) => s.session?.audience === 'customer' ? s.session.id : undefined)
  const preference = useEngagement<{ enabled: boolean }>(
    'mail-preference',
    !!owner
  )
  return (
    <ContentSection title={t('personalProfile.title')}>
      <ProfileForm />
      {owner && (
        <div className='pb-[calc(6rem+env(safe-area-inset-bottom))] md:pb-6'>
          <ActiveSessions key={owner} owner={owner} />
          <div
            id='mail-preference'
            className='mt-5 flex max-w-5xl items-center justify-between gap-4 rounded-xl border bg-card px-5 py-3.5'
          >
            <label className='font-medium' htmlFor='mail-subscription'>
              {t('campaign.preference')}
            </label>
            <SwitchLabeled
              containedMotion
              id='mail-subscription'
              disabled={!preference.data || preference.busy}
              checked={preference.data?.enabled ?? false}
              onCheckedChange={(enabled) =>
                void preference
                  .execute({ op: 'mail_preference', enabled })
                  .then(() => toast.success(t('identity.saved')))
                  .catch(() => {})
              }
            />
          </div>
        </div>
      )}
    </ContentSection>
  )
}

function ActiveSessions({ owner }: { owner: string }) {
  const { t, i18n } = useTranslation()
  const timezone = useSiteTimezone()
  const client = useQueryClient()
  const [selected, setSelected] = useState<CustomerSession>()
  const heading = useRef<HTMLHeadingElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const queryKey = ['customer-sessions', owner]
  const sessions = useQuery({ queryKey, queryFn: ({ signal }) => customerSessions.list(signal) })
  const revoke = useMutation({
    mutationFn: customerSessions.revoke,
    onSuccess: async (_, id) => {
      if (useIdentitySession.getState().session?.id !== owner) return
      client.setQueryData<CustomerSession[]>(queryKey, (items) => items?.filter((session) => session.id !== id))
      setSelected(undefined)
      await client.invalidateQueries({ queryKey })
      toast.success(t('personalProfile.sessions.revoked'))
    },
    onError: (error) => toast.error(error.message),
  })
  const format = new Intl.DateTimeFormat(i18n.language, { dateStyle: 'short', timeStyle: 'short', timeZone: timezone })
  return (
    <section className='mt-5 max-w-5xl space-y-3 border-t pt-4' aria-labelledby='active-sessions'>
      <h3 ref={heading} id='active-sessions' tabIndex={-1} className='font-medium'>
        {t('personalProfile.sessions.title')}
      </h3>
      {(sessions.isPending || sessions.isError) && <QueryState error={sessions.error} retry={sessions.refetch} busy={sessions.isFetching} />}
      {sessions.data?.length === 0 && <p className='text-sm text-muted-foreground'>{t('personalProfile.sessions.empty')}</p>}
      {!!sessions.data?.length && (
        <ul className='divide-y rounded-md border'>
          {sessions.data.map((session) => (
            <li key={session.id} className='flex flex-wrap items-center justify-between gap-3 p-3'>
              <dl className='flex flex-wrap gap-x-6 gap-y-2 text-sm'>
                {([['created', session.created_at], ['lastSeen', session.last_seen_at], ['expires', session.expires_at]] as const).map(([key, value]) => (
                  <div key={key}>
                    <dt className='text-xs text-muted-foreground'>{t(`personalProfile.sessions.${key}`)}</dt>
                    <dd><time dateTime={value}>{format.format(new Date(value))}</time></dd>
                  </div>
                ))}
              </dl>
              {session.current ? <Badge variant='secondary'>{t('personalProfile.sessions.current')}</Badge> : (
                <Button type='button' variant='outline' size='sm' disabled={revoke.isPending} onClick={(event) => {
                  trigger.current = event.currentTarget
                  setSelected(session)
                }}>
                  {t('personalProfile.sessions.revoke')}
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
      <ConfirmDialog
        open={!!selected}
        onOpenChange={(open) => { if (!open && !revoke.isPending) setSelected(undefined) }}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          if (trigger.current?.isConnected && !trigger.current.disabled) trigger.current.focus()
          else heading.current?.focus()
        }}
        title={t('personalProfile.sessions.revoke')}
        desc={t('personalProfile.sessions.confirm')}
        confirmText={t('personalProfile.sessions.revoke')}
        destructive
        isLoading={revoke.isPending}
        handleConfirm={() => { if (selected && !selected.current) revoke.mutate(selected.id) }}
      />
    </section>
  )
}
