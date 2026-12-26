import type { CustomerUsageRecord } from '@/api/customer-usage'
import {
  ChargeBreakdownDetail,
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
  const format = useUsageFormat()
  const amount = format.money(record.retail_charge_usd)
  const funding = record.context?.funding
  const billingMode = funding
    ? format.funding(funding)
    : null
  const billing = record.billing
    ? {
        inputAmountDisplay: record.billing.input_amount_display,
        outputAmountDisplay: record.billing.output_amount_display,
        cacheReadAmountDisplay: record.billing.cache_read_amount_display,
        cacheWriteAmountDisplay: record.billing.cache_write_amount_display,
        inputPriceDisplay: record.billing.input_price_display,
        outputPriceDisplay: record.billing.output_price_display,
        cacheReadPriceDisplay: record.billing.cache_read_price_display,
        cacheWritePriceDisplay: record.billing.cache_write_price_display,
        standardAmountDisplay: record.billing.standard_amount_display,
        serviceTierDisplay: record.billing.service_tier_display,
        multiplierDisplay: record.billing.multiplier_display,
      }
    : null
  const details = (record.retail_charge_usd != null || funding || billing) && (
    <ChargeBreakdownDetail
      billing={billing}
      retailText={amount}
      billingMode={billingMode}
      compact={compact}
    />
  )
  return (
    <div className={compact ? 'min-w-0' : 'flex w-23 items-center'}>
      {compact && (details || (
        <div className='flex min-h-11 items-center text-xs text-muted-foreground'>{format.billingLabel()}</div>
      ))}
      <div className='grid min-w-0 flex-1 gap-0.5'>
        <span className='truncate font-mono text-xs font-semibold text-emerald-600 tabular-nums dark:text-emerald-400' title={amount}>
          {amount}
        </span>
        {billingMode && <span className='truncate text-[11px] text-muted-foreground' title={billingMode}>{billingMode}</span>}
      </div>
      {!compact && details}
    </div>
  )
}
