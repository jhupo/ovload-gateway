import { RequestErrorToast } from '@/components/request-error-toast'
import { useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { X } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { listAccountGroupOptions } from '@/api/account-groups'
import { effectiveKeyGroups, grantKeyGroup, revokeKeyGroup, type ModelKeyGroup } from '@/api/model-keys'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { useSettingsGroups } from '@/hooks/use-settings-options'
import { Badge } from '@/components/ui/badge'
import { Skeleton } from '@/components/ui/skeleton'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import type { User } from '../data/schema'

export function UserGroupGrant({ user, onClose, restoreFocus }: {
  user: User
  onClose: () => void
  restoreFocus: () => void
}) {
  const { t } = useTranslation()
  const owner = useIdentitySession(s => s.session?.id)
  const client = useQueryClient()
  const groups = useSettingsGroups()
  const privateGroups = new Set(groups.filter((item) => item.visibility === 'private').map((item) => item.id))
  const [revoking, setRevoking] = useState<ModelKeyGroup>()
  const [revokeReason, setRevokeReason] = useState('')
  const revokeTrigger = useRef<HTMLButtonElement>(null)
  const groupInput = useRef<HTMLInputElement>(null)
  const [group, setGroup] = useState('')
  const [reason, setReason] = useState('')
  const canRead = allows('identity.keys.read', user.tenantId)
  const canSearch = allows('provider_accounts.read')
  const effective = useQuery({
    queryKey: ['user-effective-key-groups', owner, user.tenantId, user.id],
    queryFn: ({ signal }) => effectiveKeyGroups(user.tenantId, user.id, signal),
    enabled: canRead,
  })
  const options = useQuery({
    queryKey: ['grant-group-options', owner, group],
    queryFn: ({ signal }) => listAccountGroupOptions({ enabled: true, search: group, pageSize: 20 }, signal),
    enabled: canSearch,
  })
  const grant = useMutation({
    mutationFn: () => grantKeyGroup(user.tenantId, user.id, group.trim(), reason.trim()),
    onError: (error) => { toast.error(error.message, { id: 'grant-group' }) },
    onSuccess: () => {
      if (owner !== useIdentitySession.getState().session?.id) return
      if (canRead) void effective.refetch()
      toast.success(t('liveKeys.granted'))
      onClose()
    },
  })
  const revoke = useMutation({
    mutationFn: (target: ModelKeyGroup) => revokeKeyGroup(user.tenantId, user.id, target.id, revokeReason.trim()),
    onError: (error) => toast.error(error.message, { id: 'revoke-group' }),
    onSuccess: async () => {
      if (owner !== useIdentitySession.getState().session?.id) return
      await Promise.all([
        effective.refetch(),
        client.invalidateQueries({ queryKey: ['model-keys'] }),
        client.invalidateQueries({ queryKey: ['account-groups'] }),
      ])
      setRevoking(undefined)
      toast.success(t('liveKeys.groupRevoked'))
    },
  })
  const pending = grant.isPending || revoke.isPending
  return (
    <>
    <Dialog open onOpenChange={open => { if (!open && !pending) onClose() }}>
      <DialogContent onCloseAutoFocus={event => { event.preventDefault(); restoreFocus() }}>
        <DialogHeader>
          <DialogTitle>{t('liveKeys.grantGroup')}</DialogTitle>
          <DialogDescription>{user.username}</DialogDescription>
        </DialogHeader>
        {canRead && (
          <div className='space-y-2 text-sm'>
            <div>{t('liveKeys.effectiveGroups')}</div>
            {effective.isPending ? (
              <Skeleton role='status' aria-label={t('common.loading')} className='h-4 w-24' />
            ) : (
              <div className='flex max-h-40 flex-wrap gap-2 overflow-auto'>
                {effective.data?.map((item) => (
                  <Badge key={item.id} variant='secondary'>
                    {item.name}
                    {privateGroups.has(item.id) && allows('identity.keys.manage', user.tenantId) && (
                      <Button
                        type='button' size='icon-xs' variant='ghost' disabled={pending}
                        aria-label={t('liveKeys.revokeGroupNamed', { name: item.name })}
                        title={t('liveKeys.revokeGroupNamed', { name: item.name })}
                        onClick={(event) => {
                          revokeTrigger.current = event.currentTarget
                          setRevokeReason('')
                          setRevoking(item)
                        }}
                      >
                        <X aria-hidden='true' />
                      </Button>
                    )}
                  </Badge>
                ))}
              </div>
            )}
          </div>
        )}
        <form className='grid gap-3' onSubmit={event => {
          event.preventDefault()
          if (group.trim() && reason.trim() && !pending) grant.mutate()
        }}>
          <Label htmlFor='grant-group'>{t('liveKeys.groupId')}</Label>
          <Input ref={groupInput} id='grant-group' required list='grant-group-options' value={group} onChange={e => setGroup(e.target.value)} />
          <datalist id='grant-group-options'>{options.data?.items.map(g => <option key={g.id} value={g.id}>{g.name}</option>)}</datalist>
          <Label htmlFor='grant-reason'>{t('liveKeys.grantReason')}</Label>
          <Input id='grant-reason' required value={reason} onChange={e => setReason(e.target.value)} />
          {effective.error && <RequestErrorToast message={effective.error.message} retry={effective.refetch} busy={effective.isFetching} />}
          {options.error && <RequestErrorToast message={options.error.message} retry={options.refetch} busy={options.isFetching} />}
          <DialogFooter>
            <Button type='button' variant='outline' disabled={pending} onClick={onClose}>{t('common.cancel')}</Button>
            <Button disabled={!group.trim() || !reason.trim() || pending}>{t('liveKeys.grantAccess')}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
    <ConfirmDialog
      open={!!revoking}
      onOpenChange={(open) => { if (!open && !revoke.isPending) setRevoking(undefined) }}
      onCloseAutoFocus={(event) => {
        event.preventDefault()
        if (revokeTrigger.current?.isConnected && !revokeTrigger.current.disabled) revokeTrigger.current.focus()
        else groupInput.current?.focus()
      }}
      title={t('liveKeys.revokeGroup')}
      desc={t('liveKeys.revokeGroupWarning', { name: revoking?.name })}
      confirmText={t('liveKeys.revokeGroup')}
      destructive
      isLoading={revoke.isPending}
      disabled={!revokeReason.trim() || !allows('identity.keys.manage', user.tenantId)}
      handleConfirm={() => { if (revoking) revoke.mutate(revoking) }}
    >
      <div className='space-y-2'>
        <Label htmlFor='revoke-group-reason'>{t('liveKeys.grantReason')}</Label>
        <Input id='revoke-group-reason' value={revokeReason} disabled={revoke.isPending} onChange={(event) => setRevokeReason(event.target.value)} />
      </div>
    </ConfirmDialog>
    </>
  )
}
