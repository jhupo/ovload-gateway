import { useCallback, useMemo, type ReactNode } from 'react'
import type { ColumnDef } from '@tanstack/react-table'
import { Eye } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { DataTableColumnHeader, DataTableFrame } from '@/components/data-table'
import { RecordSummary } from '@/components/record-summary'
import type {
  ServerTableState,
  ServerFilters,
} from '@/components/data-table/server-state'
import { type UserSubscription, personalSubscriptionStatus } from './data'
import { useSubscriptionFormat } from './format'
import { SubscriptionStatusBadge } from './presentation'

export function SubscriptionTable({
  records,
  onDetails,
  server,
  onFilterChange,
  filters,
  loading,
  error,
}: {
  records: UserSubscription[]
  onDetails: (record: UserSubscription, trigger: HTMLElement) => void
  server: ServerTableState
  filters: ServerFilters
  onFilterChange: (filters: ServerFilters) => void
  loading: boolean
  error: ReactNode
}) {
  const { t } = useTranslation()
  const tr = useCallback((key: string) => t(`userSubscriptions.${key}`), [t])
  const format = useSubscriptionFormat()
  const columns = useMemo<ColumnDef<UserSubscription>[]>(() => [
    {
      accessorKey: 'plan',
      enableHiding: false,
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('plan')} />
      ),
      cell: ({ row }) => (
        <span className='font-medium whitespace-nowrap'>
          {row.original.plan}
        </span>
      ),
    },
    {
      accessorKey: 'displayId',
      meta: { label: tr('id') },
      header: tr('id'),
      cell: ({ row }) => (
        <span className='text-xs whitespace-nowrap text-muted-foreground tabular-nums'>
          #{row.original.displayId}
        </span>
      ),
    },
    {
      accessorKey: 'startsAt',
      meta: { label: t('userSubscriptions.startsAt') },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={t('userSubscriptions.startsAt')} />
      ),
      cell: ({ row }) => (
        <time
          className='text-xs whitespace-nowrap text-muted-foreground tabular-nums'
          dateTime={row.original.startsAt}
        >
          {format.date(row.original.startsAt)}
        </time>
      ),
    },
    {
      accessorKey: 'expiresAt',
      meta: { label: t('userSubscriptions.expiresAt') },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={t('userSubscriptions.expiresAt')} />
      ),
      cell: ({ row }) => (
        <time
          className='text-xs whitespace-nowrap text-muted-foreground tabular-nums'
          dateTime={row.original.expiresAt}
        >
          {format.date(row.original.expiresAt)}
        </time>
      ),
    },
    {
      accessorKey: 'priceCents',
      meta: { label: tr('paid') },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('paid')} />
      ),
      cell: ({ row }) => (
        <span className='text-sm whitespace-nowrap tabular-nums'>
          {format.cents(row.original.priceCents)}
        </span>
      ),
    },
    {
      id: 'status',
      accessorFn: (record) => personalSubscriptionStatus(record),
      meta: { label: tr('status') },
      header: tr('status'),
      filterFn: (row, id, values: string[]) =>
        values.includes(row.getValue(id)),
      cell: ({ row }) => (
        <SubscriptionStatusBadge
          status={personalSubscriptionStatus(row.original)}
        />
      ),
    },
    {
      id: 'details',
      meta: { rowActions: true },
      enableHiding: false,
      header: () => <span className='sr-only'>{tr('details')}</span>,
      cell: ({ row }) => (
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              size='icon'
              variant='ghost'
              className='size-8'
              data-subscription-detail={row.original.id}
              aria-label={`${tr('details')} · #${row.original.displayId}`}
              onClick={(event) => onDetails(row.original, event.currentTarget)}
            >
              <Eye className='size-4' />
            </Button>
          </TooltipTrigger>
          <TooltipContent>{tr('details')}</TooltipContent>
        </Tooltip>
      ),
    },
  ], [format, onDetails, t, tr])
  return (
    <DataTableFrame
      columnSizing='content'
      viewportClassName='flex-1'
      className='min-h-0 flex-1'
      data={records}
      columns={columns}
      loading={loading}
      error={error}
      mobile={(record) => (
        <RecordSummary
          title={record.plan}
          description={
            <div className='flex flex-wrap items-center gap-x-2'>
              <span className='whitespace-nowrap'>#{record.displayId}</span>
              <time dateTime={record.expiresAt}>{format.date(record.expiresAt)}</time>
            </div>
          }
          status={<SubscriptionStatusBadge status={personalSubscriptionStatus(record)} />}
          action={
            <Button
              type='button'
              size='icon'
              variant='ghost'
              className='size-11'
              data-subscription-detail={record.id}
              aria-label={`${tr('details')} · #${record.displayId}`}
              onClick={(event) => onDetails(record, event.currentTarget)}
            >
              <Eye aria-hidden='true' />
            </Button>
          }
        />
      )}
      label={t('userWorkspace.subscriptions')}
      searchPlaceholder={tr('search')}

      source={{ kind: 'page', page: server, onFilterChange, filterState: filters }}
      facetedFilters={[
        {
          columnId: 'status',
          title: tr('status'),
          options: ['active', 'scheduled', 'expired', 'revoked'].map((value) => ({
            value,
            label: tr(value),
          })),
        },
      ]}
    />
  )
}
