import type { ReactNode } from 'react'
import type { ColumnDef } from '@tanstack/react-table'
import { Brain, MoreHorizontal, Pencil, Trash2 } from 'lucide-react'
import type { UpstreamAccount } from '@/api/upstream-accounts'
import { isAccountPlatform } from '@/lib/upstream-platforms'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { DataTableColumnHeader } from '@/components/data-table'
import { accountPanels, type AccountPanel } from './panels'
import {
  AccountCapacityButton,
  AccountGroups,
  AccountIdentity,
  AccountPlan,
  AccountStatus,
  canRecoverAccount,
  QuotaSummary,
  AccountProvider,
} from './presentation'

const pinnedCellClass = 'bg-card transition-colors group-hover/row:bg-muted group-data-[state=selected]/row:bg-muted'

export function accountColumns({
  canManage,
  pending,
  tr,
  panelLabel,
  date,
  renderQuota,
  onCapacity,
  onEdit,
  onTest,
  onReauthorize,
  onDetail,
  onDelete,
  send,
}: {
  canManage: boolean
  pending: boolean
  tr: (key: string, values?: { name: string }) => string
  panelLabel: (panel: AccountPanel) => string
  date: (value: string | null) => string
  renderQuota: (account: UpstreamAccount) => ReactNode
  onCapacity: (account: UpstreamAccount) => void
  onEdit: (account: UpstreamAccount) => void
  onTest: (account: UpstreamAccount) => void
  onReauthorize: (account: UpstreamAccount) => void
  onDetail: (account: UpstreamAccount, panel: AccountPanel) => void
  onDelete: (account: UpstreamAccount) => void
  send: (action: 'toggle' | 'refresh' | 'quota' | 'recover' | 'quality', account: UpstreamAccount) => void
}): ColumnDef<UpstreamAccount>[] {
  return [
    ...(canManage
      ? [
          {
            id: 'select',
            meta: {
              className: 'sticky left-0 z-10 w-9 min-w-9 max-w-9',
              tdClassName: pinnedCellClass,
            },
            enableSorting: false,
            enableHiding: false,
            header: ({ table }) => (
              <Checkbox
                aria-label={tr('selectPage')}
                checked={
                  table.getIsAllPageRowsSelected() ||
                  (table.getIsSomePageRowsSelected() && 'indeterminate')
                }
                onCheckedChange={(checked) =>
                  table.toggleAllPageRowsSelected(!!checked)
                }
              />
            ),
            cell: ({ row }) => (
              <Checkbox
                aria-label={tr('selectAccount', {
                  name: row.original.name,
                })}
                checked={row.getIsSelected()}
                onCheckedChange={(checked) => row.toggleSelected(!!checked)}
              />
            ),
          } satisfies ColumnDef<UpstreamAccount>,
        ]
      : []),
    {
      id: 'identity',
      header: tr('account'),
      meta: {
        className: cn(
          'sticky z-10 w-44 min-w-44 max-w-52',
          canManage ? 'left-9' : 'left-0'
        ),
        tdClassName: pinnedCellClass,
      },
      enableSorting: false,
      cell: ({ row: { original: a } }) => (
        <div className='min-w-0 text-left'>
          <AccountIdentity account={a} />
        </div>
      ),
    },
    {
      accessorKey: 'provider',
      header: tr('provider'),
      enableSorting: false,
      cell: ({ row }) => <AccountProvider account={row.original} />,
    },
    {
      accessorKey: 'status',
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('status')} />
      ),
      cell: ({ row }) => <AccountStatus account={row.original} />,
    },
    {
      id: 'qualityStates',
      accessorFn: (account) => account.qualityStatus?.state ?? 'unknown',
      enableSorting: false,
      enableHiding: false,
    },
    {
      id: 'planType',
      accessorKey: 'planType',
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('plan')} />
      ),
      cell: ({ row }) => <AccountPlan account={row.original} />,
    },
    {
      id: 'groups',
      header: tr('groups'),
      enableSorting: false,
      cell: ({ row }) => <AccountGroups account={row.original} />,
    },
    {
      id: 'capacity',
      header: tr('capacity'),
      enableSorting: false,
      cell: ({ row }) => (
        <AccountCapacityButton account={row.original} onOpen={onCapacity} />
      ),
    },
    {
      id: 'quota',
      header: tr('quotaWindow'),
      enableSorting: false,
      cell: ({ row }) => renderQuota(row.original),
    },
    {
      id: 'usage',
      accessorFn: (account) => account.usage,
      meta: { label: tr('tokens') },
      enableSorting: false,
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('tokens')} />
      ),
      cell: ({ row }) => <QuotaSummary account={row.original} />,
    },
    {
      id: 'lastUsedAt',
      accessorFn: (account) => account.usage.lastUsedAt,
      meta: { label: tr('lastUsed') },
      enableSorting: false,
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('lastUsed')} />
      ),
      cell: ({ row }) => (
        <span className='text-xs text-muted-foreground tabular-nums'>
          {date(row.original.usage.lastUsedAt)}
        </span>
      ),
    },
    {
      id: 'expiresAt',
      accessorFn: (account) => account.accessTokenExpiresAt,
      meta: { label: tr('expires') },
      enableSorting: false,
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('expires')} />
      ),
      cell: ({ row }) => (
        <span className='text-xs text-muted-foreground tabular-nums'>
          {date(row.original.accessTokenExpiresAt)}
        </span>
      ),
    },
    {
      id: 'actions',
      meta: { rowActions: true },
      enableHiding: false,
      enableSorting: false,
      header: () => <span className='sr-only'>{tr('actions')}</span>,
      cell: ({ row: { original: a } }) => (
        <div className='flex justify-end'>
          <DropdownMenu modal={false}>
            <DropdownMenuTrigger asChild>
              <Button
                size='icon-sm'
                variant='ghost'
                className='text-muted-foreground shadow-none hover:text-foreground data-[state=open]:bg-muted data-[state=open]:text-foreground'
                aria-label={tr('moreActions')}
                title={tr('moreActions')}
                data-account-actions={a.id}
              >
                <MoreHorizontal className='size-4' aria-hidden='true' />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align='end' className='w-44'>
              {canManage && (
                <DropdownMenuItem
                  disabled={pending}
                  onSelect={() => onEdit(a)}
                >
                  <Pencil className='size-4' aria-hidden='true' />
                  {tr('edit')}
                </DropdownMenuItem>
              )}
              {accountPanels(a).map((panel) => (
                <DropdownMenuItem
                  key={panel}
                  onSelect={() => onDetail(a, panel)}
                >
                  {panelLabel(panel)}
                </DropdownMenuItem>
              ))}
              {canManage && (
                <>
                  <DropdownMenuSeparator />
                  {canRecoverAccount(a) && (
                    <DropdownMenuItem disabled={pending} onSelect={() => send('recover', a)}>
                      {tr('recover')}
                    </DropdownMenuItem>
                  )}
                  <DropdownMenuItem onSelect={() => onTest(a)}>
                    {tr('testConnection')}
                  </DropdownMenuItem>
                  <DropdownMenuItem disabled={pending || !!a.qualityProbing} onSelect={() => send('quality', a)}>
                    <Brain aria-hidden='true' />
                    {tr('qualityProbe')}
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    disabled={pending}
                    onSelect={() => send('toggle', a)}
                  >
                    {tr(a.enabled ? 'disable' : 'enable')}
                  </DropdownMenuItem>
                  {a.authenticationKind === 'oauth' &&
                    isAccountPlatform(a.provider) && (
                      <DropdownMenuItem
                        disabled={pending}
                        onSelect={() => onReauthorize(a)}
                      >
                        {tr('reauthorize')}
                      </DropdownMenuItem>
                    )}
                  {a.authenticationKind === 'oauth' && a.hasRefreshToken && (
                    <DropdownMenuItem
                      disabled={pending}
                      onSelect={() => send('refresh', a)}
                    >
                      {tr('refreshCredential')}
                    </DropdownMenuItem>
                  )}
                  {a.authenticationKind === 'oauth' &&
                    a.capabilities.quotaRefresh && (
                      <DropdownMenuItem
                        disabled={pending}
                        onSelect={() => send('quota', a)}
                      >
                        {tr('refreshQuota')}
                      </DropdownMenuItem>
                    )}
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    variant='destructive'
                    disabled={pending}
                    onSelect={() => onDelete(a)}
                  >
                    <Trash2 className='size-4' aria-hidden='true' />
                    {tr('delete')}
                  </DropdownMenuItem>
                </>
              )}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      ),
    },
  ]
}
