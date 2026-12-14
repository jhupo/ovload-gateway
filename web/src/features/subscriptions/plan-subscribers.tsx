import { useTranslation } from 'react-i18next'
import { useCommercePage } from '@/hooks/use-commerce-page'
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
  TableBody,
  TableRow,
  TableCell,
} from '@/components/ui/table'
import { ServerPagination } from '@/components/data-table/server-pagination'
import { QueryState } from '@/components/query-state'
import type { Plan } from '@/api/contracts/commerce'

export function PlanSubscribers({
  plan,
  onClose,
  restoreFocus,
}: {
  plan: Plan
  onClose: () => void
  restoreFocus: () => void
}) {
  const { users, records, ready, error, refresh, fetching, tableState } =
    useCommercePage('subscribers', { plan: plan.id })
  const { t, i18n } = useTranslation()
  const usersById = new Map(users.map((user) => [user.id, user]))
  const formatDate = new Intl.DateTimeFormat(i18n.resolvedLanguage, {
    timeZone: plan.timezone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  })
  const warning = error && (
    <QueryState error={error} retry={refresh} busy={fetching} />
  )
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <DialogContent
        fixedHeight
        className='sm:max-w-xl'
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          restoreFocus()
        }}
      >
        <DialogHeader>
          <DialogTitle>
            {t('subscriptions.subscribersFor', { name: plan.name })}
          </DialogTitle>
          <DialogDescription className='sr-only'>
            {t('subscriptions.active')}
          </DialogDescription>
        </DialogHeader>
        <div className='min-h-0 flex-1 overflow-auto overscroll-contain [&>[data-slot=table-container]]:overflow-visible'>
          {warning}
          {!ready && !error && <QueryState />}
          {ready && (
            <>
              <Table className='table-fixed'>
                <TableHeader className='sticky top-0 z-10 bg-background'>
                  <TableRow>
                    <TableHead>{t('subscriptions.user')}</TableHead>
                    <TableHead className='w-28 text-left'>
                      {t('subscriptions.expires')}
                    </TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {records.map((record) => {
                    const user = usersById.get(record.userId)
                    return (
                      <TableRow key={record.id}>
                        <TableCell className='py-3'>
                          <p className='truncate font-medium'>
                            {user?.username ?? record.userId}
                          </p>
                          <p
                            className='truncate text-xs text-muted-foreground'
                            title={user?.email}
                          >
                            {user?.email}
                          </p>
                        </TableCell>
                        <TableCell className='text-left text-xs tabular-nums'>
                          <time dateTime={record.end}>
                            {formatDate.format(new Date(record.end))}
                          </time>
                        </TableCell>
                      </TableRow>
                    )
                  })}
                </TableBody>
              </Table>
              {!records.length && (
                <p className='p-8 text-center text-sm text-muted-foreground'>
                  {t('common.no_data')}
                </p>
              )}
            </>
          )}
        </div>
        <ServerPagination state={tableState} />
      </DialogContent>
    </Dialog>
  )
}
