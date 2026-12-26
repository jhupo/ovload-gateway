import { CornerDownRight } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { UsageRecord } from '@/api/observability'
import { formatUsd } from '@/lib/usd'
import { formatOutputRate } from '@/lib/output-rate'
import { Badge } from '@/components/ui/badge'

import { ChargeBreakdownDetail, LatencyUsageCell, TokenUsageCell } from '@/components/data-table/usage-metric-cells'

function parseUsdAmount(text: string | null | undefined) {
  if (!text) return null
  const cleaned = text.replace(/[^0-9.-]/g, '')
  if (!cleaned) return null
  const value = Number(cleaned)
  return Number.isFinite(value) ? value : null
}

export function UsageModelCell({ record }: { record: UsageRecord }) {
  const primary = record.requestedModel ?? record.model ?? record.upstreamModel
  const mapped =
    record.upstreamModel && record.upstreamModel !== primary
      ? record.upstreamModel
      : null
  return (
    <div className='max-w-44 space-y-0.5'>
      <code
        className='block truncate font-mono text-xs font-semibold text-foreground'
        title={primary ?? undefined}
      >
        {primary ?? '—'}
      </code>
      {mapped && (
        <div
          className='flex items-center gap-1 text-[11px] text-muted-foreground'
          title={mapped}
        >
          <CornerDownRight className='size-3 shrink-0 text-blue-500' />
          <code className='truncate font-mono'>{mapped}</code>
        </div>
      )}
    </div>
  )
}

export function UsageTokenCell({ record, compact }: { record: UsageRecord; compact?: boolean }) {
  return <TokenUsageCell tokens={record.tokenDetails} compact={compact} />
}

export function UsageBillingCell({
  record,
  compact = false,
}: {
  record: UsageRecord
  compact?: boolean
}) {
  const { t, i18n } = useTranslation()
  const billing = record.billing
  const hasRetail = record.retailChargeUsd != null
  const retailText = record.retailChargeUsd != null
    ? formatUsd(record.retailChargeUsd, i18n.language)
    : '$0.00'
  const billingMode = record.fundingSource
    ? t('usage.fundingSources.' + record.fundingSource, { defaultValue: record.fundingSource })
    : null
  if (!billing && !hasRetail) {
    return compact ? (
      <div className='space-y-1.5'>
        <div className='flex min-h-11 items-center justify-between'>
          <span className='text-xs font-medium text-muted-foreground'>{t('usage.billing')}</span>
        </div>
        <div className='font-mono text-xs text-muted-foreground/50'>{'\u2014'}</div>
      </div>
    ) : <span className='font-mono text-xs text-muted-foreground/50'>{'\u2014'}</span>
  }
  const standardAmount = parseUsdAmount(billing?.standardAmountDisplay)
  const retailAmount = record.retailChargeUsd == null ? null : Number(record.retailChargeUsd)
  const userMultiplier =
    billing?.standardAmountDisplay && retailText === billing.standardAmountDisplay
      ? '1.00x'
      : retailAmount != null && Number.isFinite(retailAmount) && retailAmount > 0 && standardAmount != null && standardAmount > 0
        ? `${(retailAmount / standardAmount).toFixed(2)}x`
        : (billing?.multiplierDisplay ?? '1.00x')
  const amount = hasRetail ? retailText : (billing?.totalAmountDisplay ?? retailText)
  const amountNode = (
    <div className='min-w-0 flex-1 space-y-0.5 text-left font-mono leading-none tabular-nums'>
      <div className='truncate text-xs font-semibold text-emerald-600 dark:text-emerald-400' title={amount}>{amount}</div>
      {billing && hasRetail && <div className='truncate text-[10px] text-muted-foreground' title={billing.totalAmountDisplay}>{billing.totalAmountDisplay}</div>}
    </div>
  )
  const details = billing && (
    <ChargeBreakdownDetail
      billing={{ ...billing, multiplierDisplay: userMultiplier, accountMultiplierDisplay: billing.multiplierDisplay, accountCostDisplay: billing.totalAmountDisplay }}
      retailText={retailText}
      billingMode={billingMode}
      compact={compact}
    />
  )
  if (compact) return <div className='space-y-1.5'>{details ?? <span className='flex min-h-11 items-center text-xs text-muted-foreground'>{t('usage.billing')}</span>}{amountNode}</div>
  return <div className='flex w-23 items-center'>{amountNode}{details}</div>
}
export function UsageLatencyCell({
  record,
  compact,
}: {
  record: UsageRecord
  compact?: boolean
}) {
  const { i18n } = useTranslation()
  const rate = formatOutputRate({
    outputTokens: record.tokenDetails.outputTokens,
    firstTokenMs: record.firstTokenLatencyMs,
    totalMs: record.latencyMs,
    locale: i18n.language,
  })
  return (
    <LatencyUsageCell
      firstTokenMs={record.firstTokenLatencyMs}
      totalMs={record.latencyMs}
      startedAt={record.createdAtDisplay}
      outputRate={rate}
      requestHost={record.requestHost}
      upstream={record.latencyDetails}
      compact={compact}
    />
  )
}

export function UsageTimeCell({
  value,
  datetime,
}: {
  value: string
  datetime: string
}) {
  const parts = value?.trim().split(/\s+/)
  if (parts?.length === 2) {
    return (
      <time
        dateTime={datetime}
        title={value}
        className='grid gap-0.5 font-mono leading-none whitespace-nowrap tabular-nums'
      >
        <span className='text-xs font-bold text-foreground'>{parts[1]}</span>
        <span className='text-[11px] text-muted-foreground'>{parts[0]}</span>
      </time>
    )
  }
  return (
    <span
      className='font-mono text-xs whitespace-nowrap text-muted-foreground tabular-nums'
      title={value}
    >
      {value || '—'}
    </span>
  )
}

export function UsageTransportCell({ record }: { record: UsageRecord }) {
  const label = (value: string | null) =>
    value === 'websocket'
      ? 'WS'
      : value === 'http_sse'
        ? 'SSE'
        : value
          ? 'HTTP'
          : null
  const left = label(record.clientTransport)
  const right = label(record.upstreamTransport)
  const text =
    left && right && left !== right
      ? `${left}→${right}`
      : (left ?? right ?? '—')
  return (
    <Badge
      variant='outline'
      className='font-mono text-[10px] font-medium whitespace-nowrap'
    >
      {text}
    </Badge>
  )
}
