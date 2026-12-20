import { useCallback, useMemo, useRef, useState } from 'react'
import { type ColumnDef } from '@tanstack/react-table'
import { Eye } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { orderStatusSchema } from '@/api/contracts/commerce'
import { useCommercePage } from '@/hooks/use-commerce-page'
import { useRecordFormat } from '@/hooks/use-record-format'
import { Button } from '@/components/ui/button'
import { RecordDetailsDialog } from '@/components/record-details-dialog'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { DataTableColumnHeader, DataTableFrame } from '@/components/data-table'
import type { ServerFilters } from '@/components/data-table/server-state'
import { QueryState } from '@/components/query-state'
import { RecordSummary } from '@/components/record-summary'
import { OrderStatusBadge, orderStatusLabel } from '@/features/orders/order-status'
import type { PersonalOrder } from './data'

function cny(cents: number, currency = 'CNY') {
  return new Intl.NumberFormat(undefined, { style: 'currency', currency }).format(cents / 100)
}

export function UserOrders({ onPay }: { onPay: (id: string) => void }) {
  const { t } = useTranslation()
  const tr = useCallback((key: string) => t(`personalOrders.${key}`), [t])
  const { date } = useRecordFormat()
  const createdLabel = t('personalOrders.created')
  const [tableFilters, setTableFilters] = useState<ServerFilters>({
    search: '',
    columns: [],
  })
  const filter = (id: string) =>
    (
      tableFilters.columns.find((c) => c.id === id)?.value as
        | string[]
        | undefined
    )?.join(',') ?? 'all'
  const { orders, ready, error, fetching, refresh, tableState } = useCommercePage(
    'orders',
    {
      search: tableFilters.search,
      status: filter('status'),
      type: filter('type'),
    }
  )

  const personalOrders: PersonalOrder[] = orders.map((o) => ({
    id: o.id,
    number: o.number,
    type: o.type,
    plan: o.plan || null,
    amountCents: o.paid - (o.fee ?? 0),
    feeCents: o.fee ?? 0,
    creditCents: o.type === 'balance' ? o.credited : null,
    method: o.method,
    status: o.status,
    createdAt: o.created,
    paidAt: o.settled,
    subscriptionId: o.subscriptionId ?? null,
    subscriptionDisplayId: o.subscriptionDisplayId ?? null,
    currency: o.currency ?? 'CNY',
  }))
  const [details, setDetails] = useState<{ order: PersonalOrder; open: boolean } | null>(null)
  const selected = details?.order
  const trigger = useRef<HTMLButtonElement | null>(null)
  const list = useRef<HTMLDivElement>(null)
  const showDetails = useCallback((order: PersonalOrder, button: HTMLButtonElement) => {
    trigger.current = button
    setDetails({ order, open: true })
  }, [])
  function closeDetails() {
    setDetails((current) => current && { ...current, open: false })
  }
  const columns = useMemo<ColumnDef<PersonalOrder>[]>(() => [
    {
      accessorKey: 'number',
      enableHiding: false,
      header: tr('number'),
      cell: ({ row }) => (
        <span className='font-mono text-xs whitespace-nowrap'>{row.original.number}</span>
      ),
    },
    {
      accessorKey: 'type',
      meta: { label: tr('purchase') },
      header: tr('purchase'),
      filterFn: (row, id, values: string[]) =>
        values.includes(row.getValue(id)),
      cell: ({ row }) => (
        <div className='space-y-1'>
          <div className='font-medium'>
            {row.original.plan ?? tr('balance')}
          </div>
          {row.original.plan && (
            <div className='text-xs text-muted-foreground'>{tr('plan')}</div>
          )}
        </div>
      ),
    },
    {
      id: 'total',
      accessorFn: (order) => order.amountCents + order.feeCents,
      meta: { label: tr('amount') },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('amount')} />
      ),
      cell: ({ row }) => (
        <span className='tabular-nums'>
          {cny(
            row.original.amountCents + row.original.feeCents,
            row.original.currency
          )}
        </span>
      ),
    },
    {
      accessorKey: 'method',
      meta: { label: tr('method') },
      header: tr('method'),
      filterFn: (row, id, values: string[]) =>
        values.includes(row.getValue(id)),
      cell: ({ row }) => t(`orders.${row.original.method}`),
    },
    {
      accessorKey: 'status',
      meta: { label: tr('status') },
      header: tr('status'),
      filterFn: (row, id, values: string[]) =>
        values.includes(row.getValue(id)),
      cell: ({ row }) => <OrderStatusBadge status={row.original.status} />,
    },
    {
      accessorKey: 'createdAt',
      size: 240,
      meta: { label: createdLabel },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={createdLabel} />
      ),
      cell: ({ row }) => (
        <time
          dateTime={row.original.createdAt}
          className='text-xs text-muted-foreground tabular-nums'
        >
          {date(row.original.createdAt)}
        </time>
      ),
    },
    {
      id: 'details',
      size: 68,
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
              aria-label={`${tr('details')} · ${row.original.number}`}
              onClick={(event) => showDetails(row.original, event.currentTarget)}
            >
              <Eye className='size-4' />
            </Button>
          </TooltipTrigger>
          <TooltipContent>{tr('details')}</TooltipContent>
        </Tooltip>
      ),
    },
  ], [createdLabel, date, showDetails, t, tr])
  const fields = selected
    ? [
        [tr('number'), <span className='font-mono text-xs whitespace-nowrap'>{selected.number}</span>] as const,
        [tr('purchase'), selected.plan ?? tr('balance')],
        [tr('method'), t(`orders.${selected.method}`)],
        [tr('subtotal'), cny(selected.amountCents, selected.currency)],
        [tr('fee'), cny(selected.feeCents, selected.currency)],
        [
          tr('amount'),
          cny(selected.amountCents + selected.feeCents, selected.currency),
        ],
        ...(selected.creditCents !== null
          ? [
              [
                tr('credit'),
                new Intl.NumberFormat(undefined, {
                  style: 'currency',
                  currency: 'USD',
                  currencyDisplay: 'narrowSymbol',
                }).format(selected.creditCents / 100),
              ],
            ]
          : []),
        ...(selected.subscriptionId
          ? [[
              tr('subscriptionId'),
              selected.subscriptionDisplayId === null
                ? selected.subscriptionId
                : `#${selected.subscriptionDisplayId}`,
            ]]
          : []),
        [createdLabel, date(selected.createdAt)],
        [t('personalOrders.paidAt'), selected.paidAt ? date(selected.paidAt) : '—'],
      ]
    : []
  const warning = error && <QueryState error={error} retry={refresh} busy={fetching} />
  return (
    <>
      <div ref={list} tabIndex={-1} className='flex min-h-0 flex-1 flex-col gap-2 outline-none'>
        {ready && warning}
        <DataTableFrame
          columnSizing='content'
          viewportClassName='flex-1'
          className='min-h-0 flex-1'
          source={{ kind: 'page', page: tableState, onFilterChange: setTableFilters, filterState: tableFilters }}
          collapseBelow={{ method: 840 }}
          data={personalOrders}
          columns={columns}
          loading={!ready && !error}
          error={!ready && warning}
          mobile={(order) => (
            <RecordSummary
              title={order.plan ?? tr('balance')}
              description={<time dateTime={order.createdAt}>{date(order.createdAt)}</time>}
              status={<OrderStatusBadge status={order.status} />}
              action={
                <Button
                  type='button'
                  size='icon'
                  variant='ghost'
                  className='size-11'
                  aria-label={`${tr('details')} · ${order.number}`}
                  onClick={(event) => showDetails(order, event.currentTarget)}
                >
                  <Eye aria-hidden='true' />
                </Button>
              }
            />
          )}
          label={t('userWorkspace.orders')}
          searchPlaceholder={tr('search')}

          initialSorting={[{ id: 'createdAt', desc: true }]}
          facetedFilters={[
            {
              columnId: 'status',
              title: tr('status'),
              options: orderStatusSchema.options.map((value) => ({
                value,
                label: t(orderStatusLabel(value)),
              })),
            },
            {
              columnId: 'type',
              title: tr('purchase'),
              options: ['balance', 'plan'].map((value) => ({
                value,
                label: tr(value),
              })),
            },
          ]}
        />
      </div>
      {selected && (
        <RecordDetailsDialog
          open={details?.open ?? false}
          title={tr('details')}
          description={tr('detailsDescription')}
          closeLabel={t('common.close')}
          onClose={closeDetails}
          restoreFocus={() => {
            const source = trigger.current
            const target = source?.isConnected && source.getClientRects().length ? source : list.current
            target?.focus()
            setDetails((current) => current?.open ? current : null)
          }}
          actions={selected.status === 'pending' && (
            <Button onClick={() => {
              setDetails(null)
              onPay(selected.id)
            }}>
              {t('userRecharge.pay')}
            </Button>
          )}
        >
          <OrderStatusBadge status={selected.status} />
          <dl className='space-y-4 text-sm'>
            {fields.map(([label, value]) => (
              <div key={label} className='flex flex-wrap items-baseline justify-between gap-x-4'>
                <dt className='shrink-0 text-muted-foreground'>{label}</dt>
                <dd className='min-w-0 text-end break-all tabular-nums'>{value}</dd>
              </div>
            ))}
          </dl>
        </RecordDetailsDialog>
      )}
    </>
  )
}
