import { Link } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import type { CustomerUsageRecord } from '@/api/customer-usage'
import { Badge } from '@/components/ui/badge'
import {
  CustomerChargeCell,
  CustomerLatencyCell,
  CustomerTokenCell,
} from './metric-cells'

export function ModelName({
  record,
  truncate = false,
}: {
  record: CustomerUsageRecord
  truncate?: boolean
}) {
  const model = record.public_model_id
  return (
    <code
      className={`block text-xs font-semibold ${truncate ? 'truncate' : 'wrap-anywhere whitespace-normal'}`}
      title={model ?? undefined}
    >
      {model ?? '—'}
    </code>
  )
}

export function Reasoning({ record }: { record: CustomerUsageRecord }) {
  const value = record.context?.reasoning_effort
  return value ? (
    <Badge variant='secondary' className='max-w-full font-mono' title={value}>
      <span className='truncate'>{value}</span>
    </Badge>
  ) : (
    <span className='text-muted-foreground'>—</span>
  )
}

export function RequestType({ record }: { record: CustomerUsageRecord }) {
  const { t } = useTranslation()
  const value = record.context?.transport
  const label = value && t('liveUsage.values.' + value, { defaultValue: value })
  return label ? (
    <Badge variant='outline' className='max-w-full' title={label}>
      <span className='truncate'>{label}</span>
    </Badge>
  ) : (
    <span className='text-muted-foreground'>—</span>
  )
}

export function RequestOutcome({ record }: { record: CustomerUsageRecord }) {
  const { t } = useTranslation()
  const tone = {
    succeeded: 'bg-badge-success text-badge-success-foreground',
    failed: 'bg-badge-danger text-badge-danger-foreground',
    running: 'bg-badge-info text-badge-info-foreground',
    incomplete: 'bg-badge-warning text-badge-warning-foreground',
    cancelled: 'bg-muted text-muted-foreground',
  }
  return (
    <Badge variant='outline' className={`border-transparent ${tone[record.outcome]}`}>
      {t(`liveUsage.outcomes.${record.outcome}`)}
    </Badge>
  )
}

export function MobileRequest({ record, date, onOpen }: {
  record: CustomerUsageRecord
  date: string
  onOpen?: () => void
}) {
  const { t } = useTranslation()
  const summary = (
    <>
      <ModelName record={record} />
      <time dateTime={record.started_at} className='text-xs text-muted-foreground'>
        {date}
      </time>
    </>
  )
  const trigger = 'min-h-11 min-w-0 rounded-sm text-start hover:underline focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none'
  return (
    <div className='@container/request min-w-0 space-y-2'>
      <div className='flex flex-wrap items-start justify-between gap-x-2 gap-y-1'>
        {onOpen ? (
          <button type='button' className={trigger} onClick={onOpen}>{summary}</button>
        ) : (
          <Link to='/user/usage' search={{ request: record.request_id }} className={trigger}>
            {summary}
          </Link>
        )}
        <div className='flex min-w-0 flex-wrap items-center gap-1.5'>
          <RequestOutcome record={record} />
          <RequestType record={record} />
          {record.context?.reasoning_effort && (
            <span className='inline-flex min-w-0 items-center gap-1 text-xs text-muted-foreground'>
              {t('liveUsage.reasoning')} <Reasoning record={record} />
            </span>
          )}
        </div>
      </div>
      <div className='grid grid-cols-2 gap-x-2 border-t @[16rem]/request:grid-cols-[1fr_1fr_1.55fr]'>
        <CustomerTokenCell compact record={record} />
        <CustomerChargeCell compact record={record} />
        <CustomerLatencyCell compact record={record} />
      </div>
    </div>
  )
}
