import { useTranslation } from 'react-i18next'
import { RecordDetailsDialog } from '@/components/record-details-dialog'
import {
  type UserSubscription,
  personalSubscriptionStatus,
  quotaPeriods,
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
    [tr('id'), record.id],
    [tr('paid'), format.cents(record.priceCents)],
    [t('userSubscriptions.startsAt'), format.date(record.startsAt)],
    [t('userSubscriptions.expiresAt'), format.date(record.expiresAt)],
    ...quotaPeriods.map((period) => [
      tr(period),
      record.quotas[period].limitMicros === null
        ? tr('unlimited')
        : format.micros(record.quotas[period].limitMicros),
    ]),
  ]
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
