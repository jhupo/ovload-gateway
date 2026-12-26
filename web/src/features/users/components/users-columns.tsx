import { type ColumnDef } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import { Checkbox } from '@/components/ui/checkbox'
import { DataTableColumnHeader } from '@/components/data-table'
import { UserIdentity } from '@/components/user-identity'
import { type User } from '../data/schema'
import { UserActions, type OpenUserAction } from './user-actions'
import { UserBalance } from './user-balance'
import { UserStatusLabel } from './user-labels'
import { UserTimes } from './user-times'

export function useUsersColumns(
  canSortBalance: boolean,
  canMail: boolean,
  onOpenAction: OpenUserAction
): ColumnDef<User>[] {
  const { t } = useTranslation()
  const selection: ColumnDef<User> = {
    id: 'select',
    enableHiding: false,
    enableSorting: false,
    meta: { className: 'w-10' },
    header: ({ table }) => (
      <Checkbox
        aria-label={t('campaign.selectPage')}
        checked={
          table.getIsAllPageRowsSelected() ||
          (table.getIsSomePageRowsSelected() && 'indeterminate')
        }
        onCheckedChange={(v) => table.toggleAllPageRowsSelected(v === true)}
      />
    ),
    cell: ({ row }) => (
      <Checkbox
        aria-label={t('campaign.selectUser', { name: row.original.username })}
        disabled={!row.getCanSelect()}
        checked={row.getIsSelected()}
        onCheckedChange={(v) => row.toggleSelected(v === true)}
      />
    ),
  }
  return [
    ...(canMail ? [selection] : []),
    {
      accessorKey: 'displayId',
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title='ID' />
      ),
      cell: ({ row }) => (
        <span
          className='pl-3 text-xs whitespace-nowrap text-muted-foreground tabular-nums'
          title={row.original.id}
        >
          #{row.original.displayId}
        </span>
      ),
      enableHiding: false,
      meta: { label: 'ID', className: 'w-20 min-w-16' },
    },
    {
      accessorKey: 'username',
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={t('users.user')} />
      ),
      cell: ({ row }) => (
        <div className='max-w-72 min-w-56 pl-3 xl:w-64'>
          <UserIdentity user={row.original} />
        </div>
      ),
      enableHiding: false,
      meta: { label: t('users.user'), className: 'min-w-60' },
    },
    {
      accessorKey: 'status',
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={t('users.status')} />
      ),
      cell: ({ row }) => <UserStatusLabel status={row.original.status} />,
      enableSorting: false,
      meta: { label: t('users.status'), className: 'min-w-24' },
    },
    {
      accessorKey: 'balanceUsd',
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={t('users.balance')} />
      ),
      cell: ({ row }) => <UserBalance user={row.original} />,
      enableSorting: canSortBalance,
      meta: { label: t('users.balance'), className: 'min-w-28' },
    },
    {
      accessorKey: 'createdAt',
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={t('users.time')} />
      ),
      cell: ({ row }) => (
        <div className='py-3 pl-3'>
          <UserTimes user={row.original} />
        </div>
      ),
      meta: { label: t('users.time'), className: 'min-w-64' },
    },
    {
      id: 'actions',
      header: () => <span className='sr-only'>{t('users.actions')}</span>,
      cell: ({ row }) => <UserActions user={row.original} onOpen={onOpenAction} />,
      enableHiding: false,
      enableSorting: false,
      meta: {
        label: t('users.actions'),
        rowActions: true,
      },
    },
  ]
}
