import { useTranslation } from 'react-i18next'
import { RecordDetailsDialog } from '@/components/record-details-dialog'
import {
  type UserSubscription,
  personalSubscriptionStatus,
  quotaPeriods,
  quotaState,
} from './data'
import { useSubscriptionFormat } from './format'
import { SubscriptionStatusBadge } from './presentation'

export function SubscriptionDetails({
  record,
  open,
  onClose,
  restoreFocus,
}: {
  record: UserSubscription
  open: boolean
  onClose: () => void
  restoreFocus: () => void
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`userSubscriptions.${key}`)
  const format = useSubscriptionFormat()
  const fields = [
    [tr('id'), `#${record.displayId}`],
    [tr('paid'), format.cents(record.priceCents)],
    [t('userSubscriptions.startsAt'), format.date(record.startsAt)],
    [t('userSubscriptions.expiresAt'), format.date(record.expiresAt)],
    ...quotaPeriods.map((period) => {
      const quota = record.quotas[period]
      const { remainingMicros, exhausted } = quotaState(quota)
      const limit = quota.limitMicros === null ? tr('unlimited') : format.micros(quota.limitMicros)
      const remaining = remainingMicros === null
        ? ''
        : exhausted
          ? tr('quotaReached')
          : `${tr('remaining')} ${format.micros(remainingMicros)}`
      return [
        tr(period),
        <span key={period} className='block tabular-nums'>
          {format.micros(quota.usedMicros)} / {limit}
          {remaining && <span className='block text-xs text-muted-foreground'>{remaining}</span>}
        </span>,
      ] as const
    }),
  ] as const
  return (
    <RecordDetailsDialog
      open={open}
      title={tr('details')}
      description={tr('detailsDescription')}
      closeLabel={t('common.close')}
      onClose={onClose}
      restoreFocus={restoreFocus}
    >
          <div className='flex flex-wrap items-center justify-between gap-2'>
            <h3 className='text-lg font-semibold'>{record.plan}</h3>
            <SubscriptionStatusBadge
              status={personalSubscriptionStatus(record)}
            />
          </div>
          <dl className='space-y-4 text-sm'>
            {fields.map(([label, value]) => (
              <div
                key={label}
                className='flex items-baseline justify-between gap-4'
              >
                <dt className='text-muted-foreground'>{label}</dt>
                <dd className='min-w-0 text-end break-all tabular-nums'>
                  {value}
                </dd>
              </div>
            ))}
          </dl>
    </RecordDetailsDialog>
  )
}
