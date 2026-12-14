import { useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { useCommercePage } from '@/hooks/use-commerce-page'
import { useRecordFormat } from '@/hooks/use-record-format'
import { ServerPagination } from '@/components/data-table/server-pagination'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from '@/components/ui/dialog'
import {
  Table,
  TableHeader,
  TableHead,
  TableRow,
  TableBody,
  TableCell,
} from '@/components/ui/table'
import { QueryState } from '@/components/query-state'
import { amount } from './data'

export function PaymentHistory({
  email,
  onClose,
  restoreFocus,
}: {
  email: string | null
  onClose: () => void
  restoreFocus: () => void
}) {
  return (
    <Dialog
      open={email !== null}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      {email && (
        <HistoryContent key={email} email={email} restoreFocus={restoreFocus} />
      )}
    </Dialog>
  )
}

function HistoryContent({
  email,
  restoreFocus,
}: {
  email: string
  restoreFocus: () => void
}) {
  const { orders, ready, error, refresh, fetching, tableState } = useCommercePage(
    'orders',
    { email, status: 'paid', type: 'balance' }
  )
  const content = useRef<HTMLDivElement>(null)
  const { t } = useTranslation()
  const format = useRecordFormat()
  const tr = (key: string) => t('orders.' + key)
  return (
    <DialogContent
      ref={content}
      onOpenAutoFocus={(event) => {
        event.preventDefault()
        content.current
          ?.querySelector<HTMLButtonElement>('[data-slot="dialog-close"]')
          ?.focus()
      }}
      onCloseAutoFocus={(event) => {
        event.preventDefault()
        restoreFocus()
      }}
      fixedHeight
      className='sm:max-w-2xl'
    >
      <DialogHeader>
        <DialogTitle>{tr('history')}</DialogTitle>
        <DialogDescription className='sr-only'>{email}</DialogDescription>
      </DialogHeader>
      <div className='min-h-0 flex-1 space-y-4 overflow-auto overscroll-contain'>
        <div>
          {orders[0] && <p className='font-medium'>{orders[0].user}</p>}
          <p className='truncate text-sm text-muted-foreground'>{email}</p>
        </div>
        {ready && (
          <dl className='grid grid-cols-2 gap-4 rounded-lg border p-4'>
            <div>
              <dt className='text-xs text-muted-foreground'>{tr('pagePaid')}</dt>
              <dd className='mt-1 text-xl font-semibold tabular-nums'>
                {amount(orders.reduce((sum, row) => sum + row.paid, 0), 'CNY')}
              </dd>
            </div>
            <div>
              <dt className='text-xs text-muted-foreground'>{tr('paidOrders')}</dt>
              <dd className='mt-1 text-xl font-semibold tabular-nums'>
                {tableState.total}
              </dd>
            </div>
          </dl>
        )}
        {ready && error && <QueryState error={error} retry={refresh} busy={fetching} />}
        <Table className='table-fixed'>
          <TableHeader>
            <TableRow>
              <TableHead>{tr('number')}</TableHead>
              <TableHead className='w-24'>{tr('purchase')}</TableHead>
              <TableHead className='w-20 text-left'>{tr('paidAmount')}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {orders.map((row) => (
              <TableRow key={row.id}>
                <TableCell>
                  <p className='truncate text-xs' title={row.number}>
                    {row.number}
                  </p>
                  {row.settled && (
                    <time
                      className='text-xs text-muted-foreground'
                      dateTime={row.settled}
                    >
                      {format.date(row.settled)}
                    </time>
                  )}
                </TableCell>
                <TableCell className='text-xs'>
                  {tr('balance')}
                </TableCell>
                <TableCell className='text-left text-xs tabular-nums'>
                  {amount(row.paid, row.currency ?? 'CNY')}
                </TableCell>
              </TableRow>
            ))}
            {!orders.length && (
              <TableRow>
                <TableCell colSpan={3} className='h-24 text-center'>
                  {ready ? t('data_table.no_results') : <QueryState error={error} retry={refresh} busy={fetching} />}
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
      <ServerPagination state={tableState} />
    </DialogContent>
  )
}
