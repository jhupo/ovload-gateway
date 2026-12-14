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
    />
  )
}

export function CustomerChargeCell({ record, compact }: MetricProps) {
  const { t } = useTranslation()
  const format = useUsageFormat()
  const amount = format.money(record.retail_charge_usd)
  const state = record.retail_state
    ? t('liveUsage.billingStates.' + record.retail_state)
    : null
  const funding = record.context?.funding
  const unit = record.context?.billing_unit
  const details = (record.retail_charge_usd != null ||
    state ||
    funding ||
    unit) && (
    <MetricDetail caption={compact ? t('usage.billing') : undefined} title={t('liveUsage.chargeDetails')}>
      <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
        <MetricDetailRow
          label={t('liveUsage.charge')}
          value={amount}
          className='font-bold text-emerald-600 dark:text-emerald-400'
        />
        <MetricDetailRow label={t('liveUsage.status')} value={state ?? '—'} />
        <MetricDetailRow
          label={t('liveUsage.funding')}
          value={
            funding
              ? t('liveUsage.values.' + funding, { defaultValue: funding })
              : '—'
          }
        />
        <MetricDetailRow
          label={t('liveUsage.billing_unit')}
          value={
            unit ? t('liveUsage.values.' + unit, { defaultValue: unit }) : '—'
          }
        />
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
        {state && (
          <span className='truncate text-[11px] text-muted-foreground' title={state}>
            {state}
          </span>
        )}
      </div>
      {!compact && details}
    </div>
  )
}
