import type { ColumnDef } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import { useCommercePage } from '@/hooks/use-commerce-page'
import { useRecordFormat } from '@/hooks/use-record-format'
import { DataTableFrame } from '@/components/data-table'
import { QueryState } from '@/components/query-state'
import type { Redemption, RedemptionCode } from '@/api/contracts/commerce'

export function RedemptionHistory({ code }: { code: RedemptionCode }) {
  const { t } = useTranslation()
  const format = useRecordFormat()
  const result = useCommercePage('code-history', { plan: code.id }, 10)
  const columns: ColumnDef<Redemption>[] = [
    {
      accessorKey: 'user',
      header: t('subscriptions.user'),
      cell: ({ row }) => (
        <div>
          <p>{row.original.user}</p>
          <p className='text-xs text-muted-foreground'>{row.original.email}</p>
        </div>
      ),
    },
    {
      accessorKey: 'at',
      header: t('orders.created'),
      cell: ({ row }) => format.date(row.original.at),
    },
  ]
  const warning = result.error && (
    <QueryState error={result.error} retry={result.refresh} busy={result.fetching} />
  )
  return (
    <div className='flex min-h-0 flex-col gap-4'>
      {result.ready && warning}
      <DataTableFrame
        data={result.history}
        columns={columns}
        source={{ kind: 'page', page: result.tableState }}
        loading={!result.ready && !result.error}
        error={!result.ready && warning}
        label={t('redemption.history')}
        mobile={(row) => (
          <div className='space-y-1'>
            <p>{row.user}</p>
            <p className='text-xs text-muted-foreground'>{row.email}</p>
            <p className='text-xs'>{format.date(row.at)}</p>
          </div>
        )}
      />
    </div>
  )
}
