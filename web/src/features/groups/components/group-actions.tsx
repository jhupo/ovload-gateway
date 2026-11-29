import { useRef } from 'react'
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
  onEdit: (group: AccountGroup, button: HTMLButtonElement) => void
  onOverrides: (group: AccountGroup, button: HTMLButtonElement) => void
  onToggle: (group: AccountGroup) => void
  onDelete: (group: AccountGroup, button: HTMLButtonElement) => void
}

export function GroupActions({
  group,
  writable,
  pending,
  onEdit,
  onOverrides,
  onToggle,
  onDelete,
}: GroupActionsOptions & { group: AccountGroup }) {
  const { t } = useTranslation()
  const triggerRef = useRef<HTMLButtonElement>(null)
  const triggerEl = () => triggerRef.current!
  return (
    <div className='flex justify-end'>
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <Button
            ref={triggerRef}
            variant='ghost'
            size='icon'
            className='size-8 text-muted-foreground shadow-none hover:text-foreground data-[state=open]:bg-muted data-[state=open]:text-foreground'
            aria-label={`${t('groups.actions')} ${group.name}`}
          >
            <Ellipsis className='size-4' aria-hidden='true' />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align='end' className='w-40'>
          <DropdownMenuItem
            disabled={pending || !writable}
            onSelect={() => onEdit(group, triggerEl())}
          >
            <Pencil className='size-4' aria-hidden='true' />
            {t('groups.edit')}
          </DropdownMenuItem>
          <DropdownMenuItem
            disabled={pending}
            onSelect={() => onOverrides(group, triggerEl())}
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
            onSelect={() => onDelete(group, triggerEl())}
          >
            <Trash2 className='size-4' aria-hidden='true' />
            {t('groups.delete')}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}
