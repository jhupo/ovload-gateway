import { type Row } from '@tanstack/react-table'
import { ChevronDown } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/ui/collapsible'
import { UserIdentity } from '@/components/user-identity'
import { type User } from '../data/schema'
import { UserActions, type OpenUserAction } from './user-actions'
import { UserBalance } from './user-balance'
import { UserStatusLabel } from './user-labels'
import { UserTimes } from './user-times'

export function UserMobileRow({ row, onOpenAction }: { row: Row<User>; onOpenAction: OpenUserAction }) {
  const { t } = useTranslation()
  const user = row.original
  const visible = new Set(row.getVisibleCells().map((cell) => cell.column.id))
  return (
    <Collapsible asChild>
      <li data-testid='user-row' className='group/user min-w-0 px-3 py-4'>
        <div className='flex min-w-0 items-start justify-between gap-2'>
          {visible.has('select') && (
            <Checkbox
              className='mt-2'
              aria-label={t('campaign.selectUser', { name: user.username })}
              disabled={!row.getCanSelect()}
              checked={row.getIsSelected()}
              onCheckedChange={(v) => row.toggleSelected(v === true)}
            />
          )}
          <div className='min-w-0 flex-1'>
            <UserIdentity user={user} />
          </div>
          {visible.has('balanceUsd') && (
            <div className='-me-2 -mt-1 shrink-0'>
              <UserBalance user={user} />
            </div>
          )}
        </div>
        <div className='mt-2 flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 ps-12'>
          <span className='shrink-0 text-xs whitespace-nowrap text-muted-foreground tabular-nums'>
            #{user.displayId}
          </span>
          {visible.has('status') && <UserStatusLabel status={user.status} />}
          <div className='ms-auto flex items-center gap-1'>
            <CollapsibleTrigger asChild>
              <Button
                variant='ghost'
                size='sm'
                className='h-9 gap-1 px-1.5 text-[11px] text-muted-foreground shadow-none'
                aria-label={t('users.time_for', { name: user.username })}
              >
                {t('users.time')}
                <ChevronDown
                  className='size-3 transition-transform group-data-[state=open]/user:rotate-180 motion-reduce:transition-none'
                  aria-hidden='true'
                />
              </Button>
            </CollapsibleTrigger>
            <UserActions user={user} onOpen={onOpenAction} />
          </div>
        </div>
        <CollapsibleContent className='ps-12 pt-3'>
          <div className='space-y-2 border-t border-dashed pt-3'>
            {visible.has('createdAt') && <UserTimes user={user} />}
          </div>
        </CollapsibleContent>
      </li>
    </Collapsible>
  )
}
