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
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { DataTablePaginationControls } from '@/components/data-table/pagination'
import { QueryState } from '@/components/query-state'
import { ContentSection } from '@/components/layout/content-section'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { ProfileForm } from './profile-form'

const sessionTimeColumns = [
  ['created_at', 'personalProfile.sessions.created'],
  ['last_seen_at', 'personalProfile.sessions.lastSeen'],
  ['expires_at', 'personalProfile.sessions.expires'],
] as const

export function SettingsProfile() {
  const { t } = useTranslation()
  const owner = useIdentitySession((s) => s.session?.audience === 'customer' ? s.session.id : undefined)
  return (
    <ContentSection title={t('personalProfile.title')}>
      <ProfileForm />
      {owner && (
        <div className='pb-[calc(6rem+env(safe-area-inset-bottom))] md:pb-6'>
          <ActiveSessions key={owner} owner={owner} />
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
  const [requestedPage, setPageIndex] = useState(0)
  const [pageSize, setPageSize] = useState(5)
  const heading = useRef<HTMLHeadingElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const queryKey = ['customer-sessions', owner]
  const sessions = useQuery({ queryKey, queryFn: ({ signal }) => customerSessions.list(signal) })
  const preference = useEngagement<{ enabled: boolean }>('mail-preference', true)
  const total = sessions.data?.length ?? 0
  const pageCount = Math.max(1, Math.ceil(total / pageSize))
  const pageIndex = Math.min(requestedPage, pageCount - 1)
  const visibleSessions = sessions.data?.slice(pageIndex * pageSize, (pageIndex + 1) * pageSize)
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
    <section className='mt-5 max-w-5xl space-y-4 rounded-xl border bg-card p-5 shadow-xs' aria-labelledby='active-sessions'>
      <div className='flex flex-wrap items-center justify-between gap-3'>
        <h3 ref={heading} id='active-sessions' tabIndex={-1} className='font-medium'>
          {t('personalProfile.sessions.title')}
        </h3>
        <div id='mail-preference' className='ms-auto flex min-w-0 items-center gap-3'>
          <label className='text-sm font-medium' htmlFor='mail-subscription'>
            {t('campaign.preference')}
          </label>
          <SwitchLabeled
            containedMotion
            id='mail-subscription'
            className='shrink-0'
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
      {(sessions.isPending || sessions.isError) && <QueryState error={sessions.error} retry={sessions.refetch} busy={sessions.isFetching} />}
      {sessions.data?.length === 0 && <p className='text-sm text-muted-foreground'>{t('personalProfile.sessions.empty')}</p>}
      {!!visibleSessions?.length && (
        <Table aria-labelledby='active-sessions'>
          <TableHeader>
            <TableRow>
              <TableHead scope='col'>{t('users.status')}</TableHead>
              {sessionTimeColumns.map(([field, label]) => (
                <TableHead key={field} scope='col'>{t(label)}</TableHead>
              ))}
              <TableHead scope='col' rowActions>{t('common.actions')}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {visibleSessions.map((session) => (
              <TableRow key={session.id}>
                <TableCell>
                  {session.current ? (
                    <Badge variant='secondary'>{t('personalProfile.sessions.current')}</Badge>
                  ) : <span className='text-muted-foreground'>{'\u2014'}</span>}
                </TableCell>
                {sessionTimeColumns.map(([field]) => (
                  <TableCell key={field}>
                    <time dateTime={session[field]}>{format.format(new Date(session[field]))}</time>
                  </TableCell>
                ))}
                <TableCell rowActions>
                  {!session.current && (
                    <Button type='button' variant='outline' size='sm' disabled={revoke.isPending} onClick={(event) => {
                      trigger.current = event.currentTarget
                      setSelected(session)
                    }}>
                      {t('personalProfile.sessions.revoke')}
                    </Button>
                  )}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
      {total > pageSize && (
        <DataTablePaginationControls
          compact
          pageIndex={pageIndex}
          pageSize={pageSize}
          pageCount={pageCount}
          pageSizeOptions={[5, 10, 20]}
          onPageChange={setPageIndex}
          onPageSizeChange={(size) => {
            setPageSize(size)
            setPageIndex(0)
          }}
        />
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
