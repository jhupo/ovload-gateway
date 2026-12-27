import type { ColumnDef } from '@tanstack/react-table'
import { Eye } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { CustomerUsageRecord } from '@/api/customer-usage'
import { DataTableColumnHeader } from '@/components/data-table'
import { ReasoningEffortBadge } from '@/components/data-table/usage-metric-cells'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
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
      | 'user_agent'
      | 'funding',
    labelKey: string = key,
  ): ColumnDef<CustomerUsageRecord> => ({
    id: key,
    accessorFn: (row) => row.context?.[key],
    meta: { label: tr(labelKey) },
    header: tr(labelKey),
    cell: ({ getValue }) => {
      const value = getValue<string | null>()
      const text =
        value && key === 'funding'
          ? t('usage.fundingSources.' + value)
          : value && key === 'transport'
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
    {
      id: 'reasoning_effort',
      accessorFn: (row) => row.context?.reasoning_effort,
      meta: { label: tr('reasoning_effort') },
      header: tr('reasoning_effort'),
      cell: ({ getValue }) => (
        <ReasoningEffortBadge value={getValue<string | null>()} />
      ),
    },
    field('endpoint'),
    field('ip'),
    field('group_name'),
    { id: 'compact', enableHiding: false },
    field('transport'),
    field('funding', 'billingMode'),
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
      header: tr('outcome'),
      meta: { label: tr('outcome') },
      cell: ({ row }) => (
        <Badge variant={row.original.outcome === 'succeeded' ? 'success' : row.original.outcome === 'failed' ? 'destructive' : 'secondary'}>
          {tr('outcomes.' + row.original.outcome)}
        </Badge>
      ),
    },
    {
      accessorKey: 'retail_state',
      header: t('usage.billingState'),
      meta: { label: t('usage.billingState') },
      cell: ({ row }) => row.original.retail_state ? tr('billingStates.' + row.original.retail_state) : '\u2014',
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
        <time dateTime={record.started_at} className='font-mono text-xs whitespace-nowrap tabular-nums'>
          {format.date(record.started_at)}
        </time>
      ),
    },
    field('user_agent'),
    {
      id: 'actions',
      meta: { rowActions: true },
      enableHiding: false,
      enableSorting: false,
      header: () => <span className='sr-only'>{t('common.actions')}</span>,
      cell: ({ row }) => (
        <div className='inline-flex shrink-0 items-center gap-0.5 align-middle'>
          <Button
            type='button'
            variant='ghost'
            size='icon-sm'
            aria-label={tr('viewRequest') + ' ' + row.original.request_id}
            onClick={() => openRequest(row.original.request_id)}
          >
            <Eye aria-hidden='true' />
          </Button>
        </div>
      ),
    },
  ]
}
