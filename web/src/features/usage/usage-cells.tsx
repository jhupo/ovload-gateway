import { CornerDownRight } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { UsageRecord } from '@/api/observability'
import { formatUsd } from '@/lib/usd'
import { formatOutputRate } from '@/lib/output-rate'
import { Badge } from '@/components/ui/badge'
import { MetricDetail, MetricDetailRow } from '@/components/data-table/metric-detail'
import { LatencyUsageCell, TokenUsageCell } from '@/components/data-table/usage-metric-cells'

function parseUsdAmount(text: string | null | undefined) {
  if (!text) return null
  const cleaned = text.replace(/[^0-9.-]/g, '')
  if (!cleaned) return null
  const num = Number(cleaned)
  return Number.isFinite(num) ? num : null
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
  const hasRetail =
    record.retailChargeUsd != null && Number(record.retailChargeUsd) > 0
  const retailText =
    record.retailChargeUsd != null
      ? formatUsd(record.retailChargeUsd, i18n.language)
      : '$0.00'

  if (!billing && !hasRetail) {
    return compact ? (
      <div className='space-y-1.5'>
        <div className='flex min-h-11 items-center justify-between'>
          <span className='text-xs font-medium text-muted-foreground'>
            {t('usage.billing')}
          </span>
        </div>
        <div className='font-mono text-xs text-muted-foreground/50'>—</div>
      </div>
    ) : (
      <span className='font-mono text-xs text-muted-foreground/50'>—</span>
    )
  }

  const standardVal = parseUsdAmount(billing?.standardAmountDisplay)
  const retailVal =
    record.retailChargeUsd != null ? Number(record.retailChargeUsd) : null
  const userMultiplier =
    retailVal != null &&
    Number.isFinite(retailVal) &&
    retailVal > 0 &&
    standardVal != null &&
    standardVal > 0
      ? `${(retailVal / standardVal).toFixed(2)}x`
      : (billing?.multiplierDisplay ?? '1.00x')

  const hasCacheWrite =
    parseUsdAmount(billing?.cacheWriteAmountDisplay) != null &&
    (parseUsdAmount(billing?.cacheWriteAmountDisplay) ?? 0) > 0

  const amount = hasRetail ? retailText : (billing?.totalAmountDisplay ?? retailText)
  const amountNode = (
    <div className='min-w-0 flex-1 space-y-0.5 text-left font-mono leading-none tabular-nums'>
      <div
        className='truncate text-xs font-semibold text-emerald-600 dark:text-emerald-400'
        title={amount}
      >
        {amount}
      </div>
      {billing && hasRetail && (
        <div
          className='truncate text-[10px] text-muted-foreground'
          title={billing.totalAmountDisplay}
        >
          {billing.totalAmountDisplay}
        </div>
      )}
    </div>
  )

  const detail = billing ? (
    <MetricDetail caption={compact ? t('usage.billing') : undefined} title={t('liveUsage.chargeDetails')}>
      <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
        <MetricDetailRow
          label={t('usage.insights.inputCost')}
          value={billing.inputAmountDisplay}
          className='font-bold'
        />
        <MetricDetailRow
          label={t('usage.insights.outputCost')}
          value={billing.outputAmountDisplay}
          className='font-bold'
        />
        <MetricDetailRow
          label={t('usage.insights.inputPrice')}
          value={billing.inputPriceDisplay}
          className='font-semibold text-sky-600 dark:text-sky-400'
        />
        <MetricDetailRow
          label={t('usage.insights.outputPrice')}
          value={billing.outputPriceDisplay}
          className='font-semibold text-violet-600 dark:text-violet-400'
        />
        <MetricDetailRow
          label={t('usage.insights.cacheReadCost')}
          value={billing.cacheReadAmountDisplay}
          className='font-bold'
        />
        {hasCacheWrite && (
          <MetricDetailRow
            label={t('usage.insights.cacheWriteCost')}
            value={billing.cacheWriteAmountDisplay}
            className='font-bold'
          />
        )}
      </dl>

      <dl className='space-y-1.5 border-t pt-2.5 text-muted-foreground tabular-nums'>
        <MetricDetailRow
          label={t('usage.insights.serviceTier')}
          value={billing.serviceTierDisplay}
          className='font-bold text-cyan-600 dark:text-cyan-400'
        />
        <MetricDetailRow
          label={t('usage.insights.multiplier')}
          value={userMultiplier}
          className='font-bold text-blue-600 dark:text-blue-400'
        />
        <MetricDetailRow
          label={t('usage.insights.original')}
          value={billing.standardAmountDisplay}
          className='font-bold'
        />
        <MetricDetailRow
          label={t('usage.insights.userCharge')}
          value={retailText}
          className='font-bold text-emerald-600 dark:text-emerald-400'
        />
      </dl>

      <dl className='space-y-1.5 border-t pt-2.5 text-muted-foreground tabular-nums'>
        <MetricDetailRow
          label={t('usage.insights.accountMultiplier')}
          value={billing.multiplierDisplay}
          className='font-bold text-blue-600 dark:text-blue-400'
        />
        <MetricDetailRow
          label={t('usage.insights.accountCost')}
          value={billing.totalAmountDisplay}
          className='font-bold text-emerald-600 dark:text-emerald-400'
        />
      </dl>
    </MetricDetail>
  ) : null

  if (compact) {
    return (
      <div className='space-y-1.5'>
        {detail ?? <span className='flex min-h-11 items-center text-xs text-muted-foreground'>{t('usage.billing')}</span>}
        {amountNode}
      </div>
    )
  }

  return (
    <div className='flex w-23 items-center'>
      {amountNode}
      {detail}
    </div>
  )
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
