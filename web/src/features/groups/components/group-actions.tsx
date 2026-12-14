import { createContext, useContext, type PropsWithChildren } from 'react'
import type { CellContext } from '@tanstack/react-table'
import { Ellipsis, Pencil, Power, SlidersHorizontal, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { AccountGroup } from '@/api/account-groups'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'

export type GroupActionsOptions = {
  writable: boolean
  pending: boolean
  onEdit: (group: AccountGroup) => void
  onOverrides: (group: AccountGroup) => void
  onToggle: (group: AccountGroup) => void
  onDelete: (group: AccountGroup) => void
}

const GroupActionsContext = createContext<GroupActionsOptions | null>(null)

export function GroupActionsProvider({
  value,
  children,
}: PropsWithChildren<{ value: GroupActionsOptions }>) {
  return <GroupActionsContext value={value}>{children}</GroupActionsContext>
}

export function GroupActions({ row }: CellContext<AccountGroup, unknown>) {
  const { t } = useTranslation()
  const actions = useContext(GroupActionsContext)
  if (!actions) throw new Error('GroupActions requires GroupActionsProvider')
  const { writable, pending, onEdit, onOverrides, onToggle, onDelete } = actions
  const group = row.original
  return (
    <div className='flex justify-end'>
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <Button
            data-group-actions={group.id}
            variant='ghost'
            size='icon'
            className='size-11 text-muted-foreground lg:size-8 shadow-none hover:text-foreground data-[state=open]:bg-muted data-[state=open]:text-foreground'
            aria-label={`${t('groups.actions')} ${group.name}`}
          >
            <Ellipsis className='size-4' aria-hidden='true' />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align='end' className='w-40'>
          <DropdownMenuItem
            disabled={pending || !writable}
            onSelect={() => onEdit(group)}
          >
            <Pencil className='size-4' aria-hidden='true' />
            {t('groups.edit')}
          </DropdownMenuItem>
          <DropdownMenuItem
            disabled={pending}
            onSelect={() => onOverrides(group)}
          >
            <SlidersHorizontal className='size-4' aria-hidden='true' />
            {t('groups.exclusive')}
          </DropdownMenuItem>
          <DropdownMenuItem
            disabled={pending || !writable}
            onSelect={() => onToggle(group)}
          >
            <Power className='size-4' aria-hidden='true' />
            {t(group.enabled ? 'channelGroups.disable' : 'channelGroups.enable')}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            variant='destructive'
            disabled={pending || !writable}
            onSelect={() => onDelete(group)}
          >
            <Trash2 className='size-4' aria-hidden='true' />
            {t('groups.delete')}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}
