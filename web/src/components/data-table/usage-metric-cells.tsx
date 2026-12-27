import { Archive, ArrowDown, ArrowUp } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { Badge } from '@/components/ui/badge'
import { MetricDetail, MetricDetailRow } from './metric-detail'

export function ReasoningEffortBadge({
  value,
  preset,
}: {
  value: string | null | undefined
  preset?: string | null
}) {
  return value ? (
    <span className='inline-flex max-w-full items-center gap-1'>
      <Badge variant='outline' className='h-5 max-w-full px-1.5 font-mono text-[11px]'>
        <span className='truncate'>{value}</span>
      </Badge>
      {preset && (
        <Badge variant='secondary' className='h-5 max-w-full px-1.5 font-mono text-[11px]'>
          <span className='truncate'>{preset}</span>
        </Badge>
      )}
    </span>
  ) : (
    <span className='font-mono text-xs text-muted-foreground/50'>{'\u2014'}</span>
  )
}

type TokenCounts = {
  inputTokens: number | null
  outputTokens: number | null
  cachedInputTokens: number | null
  cacheWriteInputTokens: number | null
  reasoningOutputTokens: number | null
  totalTokens: number | null
}

function formatCompact(value: number | null, locale: string) {
  if (value == null) return '—'
  if (value >= 1_000_000)
    return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }).format(value / 1_000_000)}M`
  if (value >= 10_000)
    return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(value / 1_000)}K`
  return new Intl.NumberFormat(locale).format(value)
}

function formatDuration(value: number | null | undefined, locale: string) {
  if (value == null || !Number.isFinite(value)) return '—'
  if (value < 1000) return `${Math.round(value)}ms`
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }).format(value / 1000)}s`
}

function latencyTone(ms: number | null, isFirstToken: boolean) {
  if (ms == null) return 'text-muted-foreground/60'
  const warn = isFirstToken ? 2000 : 10000
  const slow = isFirstToken ? 5000 : 30000
  const critical = isFirstToken ? 10000 : 60000
  if (ms >= critical) return 'text-destructive'
  if (ms >= slow) return 'text-orange-600 dark:text-orange-400'
  if (ms >= warn) return 'text-amber-600 dark:text-amber-400'
  return 'text-emerald-600 dark:text-emerald-400'
}

export function TokenUsageCell({
  tokens: td,
  compact = false,
}: {
  tokens: TokenCounts
  compact?: boolean
}) {
  const { t, i18n } = useTranslation()
  const hasAny =
    td.inputTokens != null ||
    td.outputTokens != null ||
    td.cachedInputTokens != null ||
    td.cacheWriteInputTokens != null ||
    td.reasoningOutputTokens != null ||
    td.totalTokens != null

  if (!hasAny) {
    return compact ? (
      <div className='space-y-1.5'>
        <div className='flex min-h-11 items-center text-xs text-muted-foreground'>
          Token
        </div>
        <div className='font-mono text-xs text-muted-foreground/50'>—</div>
      </div>
    ) : (
      <span className='font-mono text-xs text-muted-foreground/50'>—</span>
    )
  }

  const fmt = (v: number | null) =>
    v == null ? '—' : new Intl.NumberFormat(i18n.language).format(v)
  const hasCache = (td.cachedInputTokens ?? 0) > 0

  const detail = (
    <MetricDetail caption={compact ? 'Token' : undefined} title={t('accounts.tokenStructure')} className='w-64'>
      <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
        {(
          [
            [t('usage.input'), fmt(td.inputTokens)],
            [t('usage.output'), fmt(td.outputTokens)],
            [t('usage.cacheRead'), fmt(td.cachedInputTokens)],
            [t('usage.cacheWrite'), fmt(td.cacheWriteInputTokens)],
            [t('accounts.reasoning'), fmt(td.reasoningOutputTokens)],
          ] as const
        ).map(([label, value]) => (
          <MetricDetailRow
            key={label}
            label={label}
            value={value}
            className='font-semibold'
          />
        ))}
      </dl>
      <div className='flex justify-between border-t pt-2 font-medium tabular-nums'>
        <span className='text-muted-foreground'>
          {t('dashboard.totalTokens')}
        </span>
        <span className='font-mono font-bold text-blue-600 dark:text-blue-400'>
          {fmt(td.totalTokens)}
        </span>
      </div>
    </MetricDetail>
  )

  const grid = (
    <div
      className={cn(
        'grid grid-cols-[12px_minmax(0,1fr)] items-center gap-x-1.5 gap-y-1 font-mono text-xs leading-none font-medium tabular-nums',
        !compact && 'min-w-0 flex-1 wrap-anywhere whitespace-normal'
      )}
    >
      <ArrowDown
        className='size-3 text-emerald-600/80 dark:text-emerald-400/80'
        aria-hidden='true'
      />
      <span
        className='text-emerald-600 dark:text-emerald-400'
        title={t('usage.input')}
      >
        {formatCompact(td.inputTokens, i18n.language)}
      </span>
      <ArrowUp
        className='size-3 text-sky-600/80 dark:text-sky-400/80'
        aria-hidden='true'
      />
      <span
        className='text-sky-600 dark:text-sky-400'
        title={t('usage.output')}
      >
        {formatCompact(td.outputTokens, i18n.language)}
      </span>
      {hasCache && (
        <>
          <Archive
            className='size-3 text-muted-foreground/80'
            aria-hidden='true'
          />
          <span
            className='text-[11px] text-muted-foreground'
            title={t('usage.cacheRead')}
          >
            {formatCompact(td.cachedInputTokens, i18n.language)}
          </span>
        </>
      )}
    </div>
  )

  if (compact) {
    return (
      <div className='min-w-0'>
        {detail}
        {grid}
      </div>
    )
  }

  return (
    <div className='flex w-22 items-center'>
      {grid}
      {detail}
    </div>
  )
}

export type ChargeBreakdown = {
  inputAmountDisplay: string
  outputAmountDisplay: string
  cacheReadAmountDisplay: string
  cacheWriteAmountDisplay: string
  inputPriceDisplay: string
  outputPriceDisplay: string
  cacheReadPriceDisplay: string
  cacheWritePriceDisplay: string
  standardAmountDisplay: string
  serviceTierDisplay: string
  multiplierDisplay: string
  totalAmountDisplay?: string
  accountMultiplierDisplay?: string
  accountCostDisplay?: string
}

function displayAmount(value: string) {
  const amount = Number(value.replace(/[^0-9.-]/g, ''))
  return Number.isFinite(amount) ? amount : null
}

export function ChargeBreakdownDetail({
  billing,
  retailText,
  billingMode,
  compact = false,
}: {
  billing?: ChargeBreakdown | null
  retailText: string
  billingMode?: string | null
  compact?: boolean
}) {
  const { t } = useTranslation()
  const hasCacheWrite =
    billing != null && (displayAmount(billing.cacheWriteAmountDisplay) ?? 0) > 0
  return (
    <MetricDetail caption={compact ? t('usage.billing') : undefined} title={t('liveUsage.chargeDetails')}>
      {billing ? (
        <>
          <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
            <MetricDetailRow label={t('usage.insights.inputCost')} value={billing.inputAmountDisplay} className='font-bold' />
            <MetricDetailRow label={t('usage.insights.outputCost')} value={billing.outputAmountDisplay} className='font-bold' />
            <MetricDetailRow label={t('usage.insights.inputPrice')} value={billing.inputPriceDisplay} className='font-semibold text-sky-600 dark:text-sky-400' />
            <MetricDetailRow label={t('usage.insights.outputPrice')} value={billing.outputPriceDisplay} className='font-semibold text-violet-600 dark:text-violet-400' />
            <MetricDetailRow label={t('usage.insights.cacheReadCost')} value={billing.cacheReadAmountDisplay} className='font-bold' />
            {hasCacheWrite && <MetricDetailRow label={t('usage.insights.cacheWriteCost')} value={billing.cacheWriteAmountDisplay} className='font-bold' />}
          </dl>
          <dl className='space-y-1.5 border-t pt-2.5 text-muted-foreground tabular-nums'>
            <MetricDetailRow label={t('usage.insights.serviceTier')} value={billing.serviceTierDisplay} className='font-bold text-cyan-600 dark:text-cyan-400' />
            <MetricDetailRow label={t('usage.insights.multiplier')} value={billing.multiplierDisplay} className='font-bold text-blue-600 dark:text-blue-400' />
            <MetricDetailRow label={t('usage.insights.original')} value={billing.standardAmountDisplay} className='font-bold' />
            <MetricDetailRow label={t('usage.insights.userCharge')} value={retailText} className='font-bold text-emerald-600 dark:text-emerald-400' />
            {billingMode && <MetricDetailRow label={t('liveUsage.billingMode')} value={billingMode} />}
          </dl>
          {billing.accountMultiplierDisplay && billing.accountCostDisplay && (
            <dl className='space-y-1.5 border-t pt-2.5 text-muted-foreground tabular-nums'>
              <MetricDetailRow label={t('usage.insights.accountMultiplier')} value={billing.accountMultiplierDisplay} className='font-bold text-blue-600 dark:text-blue-400' />
              <MetricDetailRow label={t('usage.insights.accountCost')} value={billing.accountCostDisplay} className='font-bold text-emerald-600 dark:text-emerald-400' />
            </dl>
          )}
        </>
      ) : (
        <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
          <MetricDetailRow label={t('liveUsage.charge')} value={retailText} className='font-bold text-emerald-600 dark:text-emerald-400' />
          {billingMode && <MetricDetailRow label={t('liveUsage.billingMode')} value={billingMode} />}
        </dl>
      )}
    </MetricDetail>
  )
}

type UpstreamTimings = {
  upstreamHeadersMs?: number
  firstEventMs?: number
  upstreamResponseMs?: number
  admissionDecisionMs?: number
  accountSelectionWaitMs?: number
  transportDecisionWaitMs?: number
  wsConnectMs?: number
}

export function LatencyUsageCell({
  firstTokenMs,
  totalMs,
  startedAt,
  outputRate,
  requestHost,
  upstream,
  compact = false,
}: {
  firstTokenMs: number | null
  totalMs: number | null
  startedAt: string
  outputRate: string | null
  requestHost?: string | null
  upstream?: UpstreamTimings
  compact?: boolean
}) {
  const { t, i18n } = useTranslation()
  const duration = (ms: number | null | undefined) =>
    formatDuration(ms, i18n.language)
  const metrics = [
    {
      label: 'TTFT',
      value: duration(firstTokenMs),
      tone: latencyTone(firstTokenMs, true),
    },
    {
      label: t('liveUsage.durationShort'),
      value: duration(totalMs),
      tone: latencyTone(totalMs, false),
    },
    {
      label: t('liveUsage.outputRateShort'),
      value: outputRate,
      tone: 'text-violet-600 dark:text-violet-400',
    },
  ]
  const upstreamRows = [
    [
      t('adminObservability.latencyMetrics.upstreamHeadersMs'),
      upstream?.upstreamHeadersMs,
    ],
    [
      t('adminObservability.latencyMetrics.firstEventMs'),
      upstream?.firstEventMs,
    ],
    [
      t('adminObservability.latencyMetrics.upstreamResponseMs'),
      upstream?.upstreamResponseMs,
    ],
  ] as const
  const schedulingRows = [
    [
      t('adminObservability.latencyMetrics.admissionDecisionMs'),
      upstream?.admissionDecisionMs,
    ],
    [
      t('adminObservability.latencyMetrics.accountSelectionWaitMs'),
      upstream?.accountSelectionWaitMs,
    ],
    [
      t('adminObservability.latencyMetrics.transportDecisionWaitMs'),
      upstream?.transportDecisionWaitMs,
    ],
    [t('adminObservability.latencyMetrics.wsConnectMs'), upstream?.wsConnectMs],
  ] as const
  const hasTiming =
    firstTokenMs != null || totalMs != null || outputRate != null || requestHost != null
  const details = hasTiming && (
    <MetricDetail caption={compact ? t('usage.latency') : undefined} title={t('usage.latencyBreakdown')}>
      <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
        <MetricDetailRow label={t('liveUsage.time')} value={startedAt || '—'} />
        {requestHost && <MetricDetailRow label={t('liveUsage.host')} value={requestHost} />}
        {schedulingRows.map(([label, ms]) =>
          ms == null ? null : (
            <MetricDetailRow key={label} label={label} value={duration(ms)} />
          )
        )}
      </dl>
      <dl className='space-y-1.5 border-t pt-2.5 text-muted-foreground tabular-nums'>
        {upstreamRows.map(([label, ms]) =>
          ms == null ? null : (
            <MetricDetailRow key={label} label={label} value={duration(ms)} />
          )
        )}
        <MetricDetailRow
          label={t('liveUsage.firstToken') + ' (TTFT)'}
          value={duration(firstTokenMs)}
        />
        <MetricDetailRow
          label={t('liveUsage.duration')}
          value={duration(totalMs)}
        />
      </dl>
      {outputRate && (
        <dl className='border-t pt-2.5 text-muted-foreground tabular-nums'>
          <MetricDetailRow label={t('liveUsage.outputRate')} value={outputRate} />
        </dl>
      )}
    </MetricDetail>
  )
  return (
    <div
      className={cn(
        compact
          ? 'min-w-0 @max-[16rem]/request:col-span-full @max-[16rem]/request:mt-2 @max-[16rem]/request:flex @max-[16rem]/request:items-center @max-[16rem]/request:gap-2 @max-[16rem]/request:border-t @max-[16rem]/request:pt-1 @max-[16rem]/request:[&>button]:w-auto @max-[16rem]/request:[&>button]:flex-col @max-[16rem]/request:[&>button]:justify-center'
          : 'flex w-35 items-center'
      )}
    >
      {compact && (details || (
        <div className='flex min-h-11 items-center text-xs text-muted-foreground'>{t('usage.latency')}</div>
      ))}
      {hasTiming ? (
        <dl className={cn(
          'grid min-w-0 flex-1 grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-2 gap-y-0.5 text-xs tabular-nums',
          compact && 'gap-x-1 @max-[16rem]/request:flex @max-[16rem]/request:flex-wrap @max-[16rem]/request:justify-between'
        )}>
          {metrics.map(
            ({ label, value, tone }) =>
              value != null && (
                <div className={cn('contents', compact && '@max-[16rem]/request:grid @max-[16rem]/request:min-w-0')} key={label}>
                  <dt className='text-[11px] text-muted-foreground'>{label}</dt>
                  <dd
                    title={value}
                    className={cn(
                      'font-mono font-medium',
                      compact ? 'wrap-anywhere whitespace-normal' : 'truncate',
                      tone
                    )}
                  >
                    {value}
                  </dd>
                </div>
              )
          )}
        </dl>
      ) : (
        <span className='text-xs text-muted-foreground'>—</span>
      )}
      {!compact && details}
    </div>
  )
}
