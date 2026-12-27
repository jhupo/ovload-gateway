import { Eye } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { UsageRecord } from '@/api/observability'
import { accountProviderLabel as providerLabel } from '@/lib/upstream-platforms'
import { ReasoningEffortBadge } from '@/components/data-table/usage-metric-cells'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { UsageBillingCell, UsageLatencyCell, UsageModelCell, UsageTokenCell } from './usage-cells'

export function UsageStatus({ record }: { record: UsageRecord }) {
  const { t } = useTranslation()
  const outcome = record.logicalOutcome
  const succeeded = outcome === 'succeeded'
  const variant = ({
    succeeded: 'success',
    failed: 'destructive',
    running: 'info',
    incomplete: 'warning',
    cancelled: 'neutral',
  } as Record<string, 'success' | 'destructive' | 'info' | 'warning' | 'neutral'>)[outcome] ?? 'neutral'
  const errorStatusCode =
    record.upstreamStatusCode != null && record.upstreamStatusCode >= 400
      ? record.upstreamStatusCode
      : record.clientStatusCode != null && record.clientStatusCode >= 400
        ? record.clientStatusCode
        : null
  const error = [errorStatusCode, record.errorCode].filter(Boolean).join(' · ')
  const statusCode = record.clientStatusCode ?? record.upstreamStatusCode
  const title = [
    statusCode == null ? null : `HTTP ${statusCode}`,
    record.errorCode,
    record.errorMessage,
  ]
    .filter(Boolean)
    .join(' · ')

  return (
    <div
      className='flex min-w-0 flex-col items-start gap-1'
      title={title || undefined}
    >
      <Badge
        variant={variant}
        className='h-5 shrink-0 px-2 text-[11px]'
      >
        {t('adminObservability.outcomes.' + outcome, { defaultValue: outcome })}
      </Badge>
      {!succeeded && error && (
        <span className='max-w-[180px] truncate self-stretch font-mono text-[11px] text-destructive'>
          {error}
        </span>
      )}
    </div>
  )
}

export function MobileUsageRecord({
  record,
  onSelect,
}: {
  record: UsageRecord
  onSelect: (record: UsageRecord, trigger: HTMLButtonElement) => void
}) {
  const { t } = useTranslation()
  return (
    <article
      className='@container/request space-y-2.5 text-xs'
    >
      <div className='flex items-start justify-between gap-2'>
        <div className='min-w-0 flex-1'>
          <UsageModelCell record={record} />
          {record.reasoningEffort && (
            <div className='mt-1 min-w-0'>
              <ReasoningEffortBadge value={record.reasoningEffort} preset={record.reasoningPreset} />
            </div>
          )}
          <p className='mt-1 truncate text-[11px] text-muted-foreground'>
            {[
              record.accountName ??
                record.accountId ??
                t('adminObservability.unknown'),
              providerLabel(record.provider, ''),
              record.userName ?? record.userEmail,
            ]
              .filter(Boolean)
              .join(' · ')}
          </p>
        </div>
        <UsageStatus record={record} />
      </div>
      <div className='grid grid-cols-2 gap-x-1 @[16rem]/request:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_minmax(0,1.55fr)] rounded-lg border border-border/50 bg-muted/20'>
        <div className='min-w-0 px-1.5 pb-2'>
          <UsageTokenCell record={record} compact />
        </div>
        <div className='min-w-0 px-1.5 pb-2'>
          <UsageBillingCell
            record={record}
            compact
          />
        </div>
        <div className='min-w-0 px-1.5 pb-2 @max-[16rem]/request:col-span-full'>
          <UsageLatencyCell
            record={record}
            compact
          />
        </div>
      </div>
      <div className='flex items-center justify-between text-muted-foreground tabular-nums'>
        <span className='font-mono text-[11px]'>
          {record.createdAtDisplay}
        </span>
        <Button
          variant='ghost'
          size='icon'
          className='size-11'
          aria-label={`${t('usage.viewRecord')} ${record.id}`}
          data-request-id={record.id}
          onClick={(event) => onSelect(record, event.currentTarget)}
        >
          <Eye className='size-4' />
        </Button>
      </div>
    </article>
  )
}
