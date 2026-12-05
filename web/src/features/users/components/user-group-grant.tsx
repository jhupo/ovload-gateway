import { useState } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { listAccountGroupOptions } from '@/api/account-groups'
import { effectiveKeyGroups, grantKeyGroup } from '@/api/model-keys'
import { allows, useIdentitySession } from '@/stores/identity-session'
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
    onSuccess: () => {
      if (owner !== useIdentitySession.getState().session?.id) return
      if (canRead) void effective.refetch()
      toast.success(t('liveKeys.granted'))
      onClose()
    },
  })
  return (
    <Dialog open onOpenChange={open => { if (!open && !grant.isPending) onClose() }}>
      <DialogContent onCloseAutoFocus={event => { event.preventDefault(); restoreFocus() }}>
        <DialogHeader>
          <DialogTitle>{t('liveKeys.grantGroup')}</DialogTitle>
          <DialogDescription>{user.username}</DialogDescription>
        </DialogHeader>
        {canRead && <p className='text-sm'>
          {t('liveKeys.effectiveGroups')} · {effective.isPending ? t('common.loading') : effective.error?.message ?? (effective.data?.map(g => g.name).join(', ') || '—')}
        </p>}
        <form className='grid gap-3' onSubmit={event => {
          event.preventDefault()
          if (group.trim() && reason.trim() && !grant.isPending) grant.mutate()
        }}>
          <Label htmlFor='grant-group'>{t('liveKeys.groupId')}</Label>
          <Input id='grant-group' required list='grant-group-options' value={group} onChange={e => setGroup(e.target.value)} />
          <datalist id='grant-group-options'>{options.data?.items.map(g => <option key={g.id} value={g.id}>{g.name}</option>)}</datalist>
          <Label htmlFor='grant-reason'>{t('liveKeys.grantReason')}</Label>
          <Input id='grant-reason' required value={reason} onChange={e => setReason(e.target.value)} />
          {grant.error && <p role='alert'>{grant.error.message}</p>}
          <DialogFooter>
            <Button type='button' variant='outline' disabled={grant.isPending} onClick={onClose}>{t('common.cancel')}</Button>
            <Button disabled={!group.trim() || !reason.trim() || grant.isPending}>{t('liveKeys.grantAccess')}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
