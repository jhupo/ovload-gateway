import { useRef } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Ban, Ellipsis, History, Mail, Pencil, UserCheck } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { customersApi } from '@/api/customers'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { Skeleton } from '@/components/ui/skeleton'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { RequestErrorToast } from '@/components/request-error-toast'
import { UserIdentity } from '@/components/user-identity'
import { canSendMail } from '@/features/mail-settings/campaign-api'
import { CampaignEditor } from '@/features/mail-settings/campaign-editor'
import { useUsersActions } from '../context'
import { type User } from '../data/schema'
import { UserBalanceDialog } from './user-balance'
import { UserEditor } from './user-editor'
import { UserGroupGrant } from './user-group-grant'

type UserPanel = 'edit' | 'status' | 'history' | 'group' | 'mail'
export type UserActionSelection = {
  user: User
  panel: UserPanel
  restoreFocus: () => void
}
export type OpenUserAction = (selection: UserActionSelection) => void

export function UserActions({ user, onOpen }: { user: User; onOpen: OpenUserAction }) {
  const { t } = useTranslation()
  const trigger = useRef<HTMLButtonElement>(null)
  const handingOffFocus = useRef(false)
  const actions = useUsersActions()
  const { status, tenantId } = user
  const disabled = status === 'suspended'
  const statusAction = t(disabled ? 'users.enable' : 'users.disable')
  const StatusIcon = disabled ? UserCheck : Ban
  function select(panel: UserPanel) {
    handingOffFocus.current = true
    const button = trigger.current
    onOpen({ user, panel, restoreFocus: () => button?.focus() })
  }
  return (
    <div className='flex justify-end'>
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <Button
            ref={trigger}
            variant='ghost'
            size='icon-sm'
            className='text-muted-foreground shadow-none hover:text-foreground data-[state=open]:bg-muted data-[state=open]:text-foreground'
            aria-label={t('users.actions_for', { name: user.username })}
          >
            <Ellipsis className='size-4' aria-hidden='true' />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align='end'
          className='w-40'
          onCloseAutoFocus={(event) => {
            if (handingOffFocus.current) {
              event.preventDefault()
              handingOffFocus.current = false
            }
          }}
        >
          <DropdownMenuItem
            disabled={actions.pending || !actions.canManage(user.tenantId)}
            onSelect={() => select('edit')}
          >
            <Pencil className='size-4' />
            {t('users.edit')}
          </DropdownMenuItem>
          <DropdownMenuItem
            disabled={!allows('billing.read', user.tenantId)}
            onSelect={() => select('history')}
          >
            <History className='size-4' />
            {t('users.credit_history')}
          </DropdownMenuItem>
          {allows('identity.keys.manage', tenantId) && (
            <DropdownMenuItem
              disabled={status !== 'active'}
              onSelect={() => select('group')}
            >
              {t('liveKeys.grantGroup')}
            </DropdownMenuItem>
          )}
          {canSendMail() && (
            <DropdownMenuItem
              disabled={status !== 'active'}
              onSelect={() => select('mail')}
            >
              <Mail className='size-4' />
              {t('campaign.sendUser')}
            </DropdownMenuItem>
          )}
          <DropdownMenuSeparator />
          <DropdownMenuItem
            disabled={
              actions.pending ||
              user.status === 'revoked' ||
              !actions.canManage(user.tenantId)
            }
            variant={disabled ? 'default' : 'destructive'}
            onSelect={() => select('status')}
          >
            <StatusIcon className='size-4' />
            {statusAction}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}

export function UserActionDialogs({ selection, onClose }: { selection: UserActionSelection; onClose: () => void }) {
  const { user, panel, restoreFocus } = selection
  switch (panel) {
    case 'mail':
      return <CampaignEditor users={[{ id: user.id, email: user.email, name: user.username }]} onClose={onClose} restoreFocus={restoreFocus} />
    case 'edit':
      return <UserEditor user={user} onClose={onClose} restoreFocus={restoreFocus} />
    case 'group':
      return <UserGroupGrant user={user} onClose={onClose} restoreFocus={restoreFocus} />
    case 'history':
      return <UserBalanceDialog user={user} onClose={onClose} restoreFocus={restoreFocus} />
    case 'status':
      return <UserStatusDialog user={user} onClose={onClose} restoreFocus={restoreFocus} />
  }
}

function UserStatusDialog({ user, onClose, restoreFocus }: { user: User; onClose: () => void; restoreFocus: () => void }) {
  const { t } = useTranslation()
  const actions = useUsersActions()
  const { id: userId, tenantId } = user
  const profile = useQuery({
    queryKey: ['customer-lifecycle', actions.owner, tenantId, userId],
    queryFn: ({ signal }) =>
      customersApi.get({ id: userId, tenant_id: tenantId }, signal),
    enabled: actions.canManage(user.tenantId),
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  })
  const status =
    !profile.isFetching
      ? (profile.data?.data.status ?? user.status)
      : user.status
  const disabled = status === 'suspended'
  const statusAction = t(disabled ? 'users.enable' : 'users.disable')
  async function lifecycle() {
    if (
      actions.pending ||
      profile.isFetching ||
      !profile.data?.etag ||
      status === 'revoked'
    )
      return
    const owner = actions.owner
    try {
      await actions.setActive(profile.data.data, profile.data.etag, disabled)
      if (useIdentitySession.getState().session?.id !== owner) return
      onClose()
      toast.success(t('identity.saved'))
    } catch (error) {
      if (useIdentitySession.getState().session?.id !== owner) return
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    }
  }
  return (
    <ConfirmDialog
      open
      onOpenChange={(open) => { if (!open && !actions.pending) onClose() }}
      onCloseAutoFocus={(event) => { event.preventDefault(); restoreFocus() }}
      title={statusAction}
      desc={<UserIdentity user={user} />}
      confirmText={statusAction}
      destructive={!disabled}
      isLoading={actions.pending}
      disabled={profile.isFetching || !profile.data?.etag || status === 'revoked' || !actions.canManage(tenantId)}
      handleConfirm={() => void lifecycle()}
    >
      {profile.isError && <RequestErrorToast message={profile.error.message} retry={profile.refetch} />}
      {profile.isPending && <Skeleton role='status' aria-label={t('identity.loading')} className='h-5 w-2/3' />}
    </ConfirmDialog>
  )
}
