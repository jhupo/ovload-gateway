import { useMemo } from 'react'
import { Link } from '@tanstack/react-router'
import type { ColumnDef } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import type { CustomerUsageRecord } from '@/api/customer-usage'
import { MobileRequest, ModelName, Reasoning, RequestOutcome, RequestType } from '@/features/user-usage/request-summary'
import { Card } from '@/components/ui/card'
import { DataTableColumnHeader, DataTableFrame } from '@/components/data-table'
import { useUsageFormat } from '@/features/user-usage/format'
import {
  CustomerChargeCell,
  CustomerLatencyCell,
  CustomerTokenCell,
} from '@/features/user-usage/metric-cells'

type RequestRow = CustomerUsageRecord & { id: string }

export function RecentRequests({
  items,
  loading,
  error,
}: {
  items: CustomerUsageRecord[]
  loading: boolean
  error: boolean
}) {
  const { t } = useTranslation()
  const format = useUsageFormat()
  const title = t('liveDashboard.recent')
  const model = t('liveDashboard.model')
  const time = t('liveDashboard.time')
  const requestType = t('liveDashboard.type')
  const reasoning = t('liveUsage.reasoning')
  const transport = (value: string) =>
    t('liveUsage.values.' + value, { defaultValue: value })
  const rows = useMemo(
    () => items.map((record) => ({ ...record, id: record.request_id })),
    [items]
  )
  const modelOptions = [
    ...new Set(
      items.flatMap((row) => (row.public_model_id ? [row.public_model_id] : []))
    ),
  ]
  const typeOptions = [
    ...new Set(
      items.flatMap((row) =>
        row.context?.transport ? [row.context.transport] : []
      )
    ),
  ]
  const columns: ColumnDef<RequestRow>[] = [
    {
      accessorKey: 'started_at',
      size: 180,
      meta: { label: time },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={time} />
      ),
      enableHiding: false,
      cell: ({ row: { original } }) => (
        <Link
          to='/user/usage'
          search={{ request: original.request_id }}
          className='rounded-sm font-mono text-xs whitespace-nowrap tabular-nums underline-offset-4 hover:underline focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none'
        >
          <time dateTime={original.started_at}>
            {format.date(original.started_at)}
          </time>
        </Link>
      ),
    },
    {
      accessorKey: 'public_model_id',
      size: 120,
      meta: { label: model },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={model} />
      ),
      enableHiding: false,
      filterFn: (row, id, values: string[]) =>
        values.includes(row.getValue(id)),
      cell: ({ row }) => <ModelName record={row.original} truncate />,
    },
    {
      accessorKey: 'outcome',
      size: 96,
      header: t('userDashboard.status'),
      enableHiding: false,
      cell: ({ row }) => <RequestOutcome record={row.original} />,
    },
    {
      accessorFn: (row) => row.context?.reasoning_effort,
      id: 'reasoning',
      size: 88,
      meta: { label: reasoning },
      header: reasoning,
      enableSorting: false,
      cell: ({ row }) => <Reasoning record={row.original} />,
    },
    {
      accessorFn: (row) => row.context?.transport,
      id: 'transport',
      size: 126,
      meta: { label: requestType },
      header: requestType,
      enableSorting: false,
      filterFn: (row, id, values: string[]) =>
        values.includes(row.getValue(id)),
      cell: ({ row }) => <RequestType record={row.original} />,
    },
    {
      accessorKey: 'total_tokens',
      size: 112,
      header: 'Token',
      enableSorting: false,
      cell: ({ row }) => <CustomerTokenCell record={row.original} />,
    },
    {
      accessorKey: 'retail_charge_usd',
      size: 112,
      header: t('liveDashboard.charged'),
      enableSorting: false,
      cell: ({ row }) => <CustomerChargeCell record={row.original} />,
    },
    {
      accessorKey: 'latency_ms',
      size: 172,
      header: t('liveDashboard.latency'),
      enableSorting: false,
      cell: ({ row }) => <CustomerLatencyCell record={row.original} />,
    },
  ]
  return (
    <section
      aria-labelledby='customer-recent-title'
      className='min-w-0 lg:grid lg:flex-1'
    >
      <Card className='gap-3 p-3 shadow-none sm:p-4 lg:gap-2 lg:px-3 lg:py-2'>
        <h2 id='customer-recent-title' className='text-base font-semibold'>
          {title}
        </h2>
        <DataTableFrame
          label={title}
          data={rows}
          columns={columns}
          columnSizing='fixed'
          loading={loading}
          empty={
            items.length ? t('data_table.no_results') : error ? '' : t('liveDashboard.empty')
          }
          searchPlaceholder={t('liveDashboard.search')}
          source={{
            kind: 'local',
            searchText: (row) =>
              [row.public_model_id, row.request_id].join(' '),
          }}
          facetedFilters={[
            {
              columnId: 'public_model_id',
              title: model,
              options: modelOptions.map((value) => ({ label: value, value })),
            },
            {
              columnId: 'transport',
              title: requestType,
              options: typeOptions.map((value) => ({
                label: transport(value),
                value,
              })),
            },
          ]}
          className='lg:gap-2'
          viewportClassName='lg:min-h-30 lg:[contain:size] lg:[scrollbar-gutter:stable] [&_table]:min-w-[1006px] [&_th]:px-2 [&_td]:px-2 [&_td]:py-2 [&_th]:bg-muted/50'
          mobile={(record) => (
            <MobileRequest
              record={record}
              date={format.date(record.started_at)}
            />
          )}
        />
      </Card>
    </section>
  )
}
