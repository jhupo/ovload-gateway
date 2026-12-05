import type { ColumnDef } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import type { CustomerUsageRecord } from '@/api/customer-usage'
import { Badge } from '@/components/ui/badge'
import { useUsageFormat } from './format'
import { MetricPreview, MetricRows } from './metric-preview'
import { outputRate } from './record-facts'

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
          title={r.api_key_id}
          className='block max-w-40 truncate font-medium'
        >
          {r.context?.key_name || r.api_key_id}
        </span>
      ),
    },
    {
      accessorKey: 'public_model_id',
      enableHiding: false,
      meta: { label: tr('model') },
      header: tr('model'),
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
      cell: ({ row: { original: record } }) => (
        <MetricPreview
          label={tr('tokenDetails')}
          details={
            <MetricRows
              entries={[
                [tr('input'), format.number(record.input_tokens)],
                [tr('output'), format.number(record.output_tokens)],
                [tr('cacheRead'), format.number(record.cached_input_tokens)],
                [
                  tr('cacheWrite'),
                  format.number(record.cache_write_input_tokens),
                ],
                [
                  tr('reasoning'),
                  format.number(record.reasoning_output_tokens),
                ],
                [tr('totalTokens'), format.number(record.total_tokens)],
              ]}
            />
          }
        >
          <MetricRows
            entries={[
              [tr('input'), format.number(record.input_tokens)],
              [tr('output'), format.number(record.output_tokens)],
              [tr('cacheRead'), format.compact(record.cached_input_tokens)],
            ]}
          />
        </MetricPreview>
      ),
    },
    {
      accessorKey: 'retail_charge_usd',
      meta: { label: tr('charge') },
      header: tr('charge'),
      cell: ({ row: { original: record } }) => (
        <div className='space-y-1'>
          <div className='font-medium whitespace-nowrap tabular-nums'>
            {format.money(record.retail_charge_usd)}
          </div>
          <div className='text-xs text-muted-foreground'>
            {record.retail_state
              ? tr(`billingStates.${record.retail_state}`)
              : '\u2014'}
          </div>
        </div>
      ),
    },
    {
      accessorKey: 'latency_ms',
      meta: { label: tr('latency') },
      header: tr('latency'),
      cell: ({ row: { original: record } }) => (
        <MetricRows
          entries={[
            [tr('firstToken'), format.duration(record.first_token_ms)],
            [tr('duration'), format.duration(record.latency_ms)],
            [tr('outputRate'), outputRate(record)],
          ]}
        />
      ),
    },
    {
      accessorKey: 'started_at',
      enableHiding: false,
      header: tr('time'),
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
