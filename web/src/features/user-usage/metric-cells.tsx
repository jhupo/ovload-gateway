import { useTranslation } from 'react-i18next'
import type { CustomerUsageRecord } from '@/api/customer-usage'
import { MetricDetail, MetricDetailRow } from '@/components/data-table/metric-detail'
import {
  LatencyUsageCell,
  TokenUsageCell,
} from '@/components/data-table/usage-metric-cells'
import { useUsageFormat } from './format'

type MetricProps = { record: CustomerUsageRecord; compact?: boolean }

export function CustomerTokenCell({ record, compact }: MetricProps) {
  return (
    <TokenUsageCell
      compact={compact}
      tokens={{
        inputTokens: record.input_tokens,
        outputTokens: record.output_tokens,
        cachedInputTokens: record.cached_input_tokens,
        cacheWriteInputTokens: record.cache_write_input_tokens,
        reasoningOutputTokens: record.reasoning_output_tokens,
        totalTokens: record.total_tokens,
      }}
    />
  )
}

export function CustomerLatencyCell({ record, compact }: MetricProps) {
  const format = useUsageFormat()
  return (
    <LatencyUsageCell
      compact={compact}
      firstTokenMs={record.first_token_ms}
      totalMs={record.latency_ms}
      startedAt={format.date(record.started_at)}
      outputRate={format.outputRate(record)}
      requestHost={record.context?.host}
    />
  )
}

export function CustomerChargeCell({ record, compact }: MetricProps) {
  const { t } = useTranslation()
  const format = useUsageFormat()
  const amount = format.money(record.retail_charge_usd)
  const funding = record.context?.funding
  const billingMode = funding
    ? t('usage.fundingSources.' + funding, { defaultValue: funding })
    : null
  const details = (record.retail_charge_usd != null || funding) && (
    <MetricDetail caption={compact ? t('usage.billing') : undefined} title={t('liveUsage.chargeDetails')}>
      <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
        <MetricDetailRow
          label={t('liveUsage.charge')}
          value={amount}
          className='font-bold text-emerald-600 dark:text-emerald-400'
        />
        <MetricDetailRow label={t('liveUsage.billingMode')} value={billingMode ?? '—'} />
      </dl>
    </MetricDetail>
  )
  return (
    <div
      className={compact ? 'min-w-0' : 'flex w-23 items-center'}
    >
      {compact && (details || (
        <div className='flex min-h-11 items-center text-xs text-muted-foreground'>{t('usage.billing')}</div>
      ))}
      <div className='grid min-w-0 flex-1 gap-0.5'>
        <span
          className='truncate font-mono text-xs font-semibold text-emerald-600 tabular-nums dark:text-emerald-400'
          title={amount}
        >
          {amount}
        </span>
        {billingMode && (
          <span className='truncate text-[11px] text-muted-foreground' title={billingMode}>
            {billingMode}
          </span>
        )}
      </div>
      {!compact && details}
    </div>
  )
}
