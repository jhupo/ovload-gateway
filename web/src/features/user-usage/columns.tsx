import type { ColumnDef } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import type { CustomerUsageRecord } from '@/api/customer-usage'
import { DataTableColumnHeader } from '@/components/data-table'
import { Badge } from '@/components/ui/badge'
import { useUsageFormat } from './format'
import { CustomerChargeCell, CustomerLatencyCell, CustomerTokenCell } from './metric-cells'

export function useUsageColumns(
  openRequest: (id: string) => void
): ColumnDef<CustomerUsageRecord>[] {
  const { t } = useTranslation()
  const tr = (key: string) => t(`liveUsage.${key}`)
  const format = useUsageFormat()
  const field = (
    key:
      | 'reasoning_effort'
      | 'endpoint'
      | 'ip'
      | 'group_name'
      | 'transport'
      | 'billing_unit'
      | 'user_agent'
      | 'funding'
  ): ColumnDef<CustomerUsageRecord> => ({
    id: key,
    accessorFn: (row) => row.context?.[key],
    meta: { label: tr(key) },
    header: tr(key),
    cell: ({ getValue }) => {
      const value = getValue<string | null>()
      const text =
        value && ['transport', 'funding', 'billing_unit'].includes(key)
          ? tr('values.' + value)
          : value
      return (
        <span className='block max-w-56 truncate' title={text ?? undefined}>
          {text || '—'}
        </span>
      )
    },
  })
  return [
    {
      accessorKey: 'api_key_id',
      header: tr('key'),
      meta: { label: tr('key') },
      cell: ({ row: { original: r } }) => (
        <span
          title={r.context?.key_name || r.api_key_id}
          className='block max-w-40 truncate font-medium'
        >
          {r.context?.key_name || r.api_key_id}
        </span>
      ),
    },
    {
      accessorKey: 'public_model_id',
      enableHiding: false,
      enableSorting: true,
      meta: { label: tr('model') },
      header: ({ column }) => <DataTableColumnHeader column={column} title={tr('model')} />,
      cell: ({ getValue }) => (
        <span className='font-medium whitespace-nowrap'>
          {getValue<string | null>() ?? '\u2014'}
        </span>
      ),
    },
    field('reasoning_effort'),
    field('endpoint'),
    field('ip'),
    field('group_name'),
    { id: 'compact', enableHiding: false },
    field('transport'),
    field('billing_unit'),
    {
      accessorKey: 'operation',
      meta: { label: tr('operation') },
      header: tr('operation'),
      cell: ({ getValue }) => (
        <span className='text-xs'>{getValue<string>()}</span>
      ),
    },
    {
      accessorKey: 'outcome',
      meta: { label: tr('outcome') },
      header: tr('outcome'),
      cell: ({ row: { original: record } }) => (
        <div className='flex items-center gap-2'>
          <Badge
            variant='secondary'
            className={
              record.outcome === 'succeeded'
                ? 'bg-badge-success text-badge-success-foreground'
                : record.outcome === 'failed'
                  ? 'bg-badge-danger text-badge-danger-foreground'
                  : record.outcome === 'running'
                    ? 'bg-badge-info text-badge-info-foreground'
                    : 'bg-badge-warning text-badge-warning-foreground'
            }
          >
            {tr(`outcomes.${record.outcome}`)}
          </Badge>
          {record.client_status_code !== null && (
            <span className='text-xs text-muted-foreground tabular-nums'>
              {record.client_status_code}
            </span>
          )}
        </div>
      ),
    },
    {
      accessorKey: 'total_tokens',
      meta: { label: tr('tokens') },
      header: tr('tokens'),
      cell: ({ row }) => <CustomerTokenCell record={row.original} />,
    },
    {
      accessorKey: 'retail_charge_usd',
      meta: { label: tr('charge') },
      header: tr('charge'),
      cell: ({ row }) => <CustomerChargeCell record={row.original} />,
    },
    {
      accessorKey: 'latency_ms',
      meta: { label: tr('latency') },
      header: tr('latency'),
      cell: ({ row }) => <CustomerLatencyCell record={row.original} />,
    },
    {
      accessorKey: 'started_at',
      enableHiding: false,
      enableSorting: true,
      header: ({ column }) => <DataTableColumnHeader column={column} title={tr('time')} />,
      cell: ({ row: { original: record } }) => (
        <button
          type='button'
          className='text-left underline underline-offset-2'
          onClick={() => openRequest(record.request_id)}
        >
          <time dateTime={record.started_at}>
            {format.date(record.started_at)}
          </time>
        </button>
      ),
    },
    field('funding'),
    field('user_agent'),
  ]
}
