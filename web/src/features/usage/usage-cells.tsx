import {
  Archive,
  ArrowDown,
  ArrowUp,
  CornerDownRight,
  Info,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { UsageRecord } from '@/api/observability'
import { formatUsd } from '@/lib/usd'
import { Badge } from '@/components/ui/badge'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover'

function formatCompact(value: number | null, locale: string) {
  if (value == null) return '0'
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

function parseUsdAmount(text: string | null | undefined) {
  if (!text) return null
  const cleaned = text.replace(/[^0-9.-]/g, '')
  if (!cleaned) return null
  const num = Number(cleaned)
  return Number.isFinite(num) ? num : null
}

function computeThroughput(record: UsageRecord) {
  const outTokens = record.tokenDetails.outputTokens
  const totalMs = record.latencyMs
  const ttftMs = record.firstTokenLatencyMs
  const genMs =
    totalMs != null && ttftMs != null && totalMs > ttftMs
      ? totalMs - ttftMs
      : totalMs
  return outTokens != null && outTokens > 0 && genMs != null && genMs > 0
    ? (outTokens * 1000) / genMs
    : null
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

function DetailTrigger({
  label,
  title,
  widthClass = 'w-64',
  children,
}: {
  label: string
  title: string
  widthClass?: string
  children: React.ReactNode
}) {
  return (
    <Popover>
      <PopoverTrigger asChild>
        <button
          type='button'
          aria-label={label}
          className="relative inline-flex size-6 shrink-0 touch-manipulation items-center justify-center rounded-md text-muted-foreground/70 transition-colors before:absolute before:-inset-2 before:content-[''] hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
        >
          <Info className='size-3.5' />
        </button>
      </PopoverTrigger>
      <PopoverContent
        align='end'
        className={`${widthClass} space-y-2.5 p-3.5 text-xs shadow-xl`}
      >
        <p className='text-sm font-semibold text-foreground'>{title}</p>
        {children}
      </PopoverContent>
    </Popover>
  )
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

export function UsageTokenCell({
  record,
  compact = false,
}: {
  record: UsageRecord
  compact?: boolean
}) {
  const { t, i18n } = useTranslation()
  const td = record.tokenDetails
  const hasAny =
    td.inputTokens != null ||
    td.outputTokens != null ||
    td.cachedInputTokens != null ||
    td.totalTokens != null

  if (!hasAny) {
    return compact ? (
      <div className='space-y-1.5'>
        <div className='flex h-5 items-center justify-between'>
          <span className='text-[10px] font-medium text-muted-foreground'>
            Token
          </span>
        </div>
        <div className='font-mono text-xs text-muted-foreground/50'>—</div>
      </div>
    ) : (
      <div className='w-[124px] pr-8 text-right font-mono text-xs text-muted-foreground/50'>
        —
      </div>
    )
  }

  const fmt = (v: number | null) =>
    v == null ? '—' : new Intl.NumberFormat(i18n.language).format(v)
  const hasCache = (td.cachedInputTokens ?? 0) > 0

  const detail = (
    <DetailTrigger
      label={t('accounts.tokenStructure')}
      title={t('accounts.tokenStructure')}
    >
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
          <div key={label} className='flex justify-between gap-3'>
            <dt>{label}</dt>
            <dd className='font-mono font-semibold text-foreground'>{value}</dd>
          </div>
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
    </DetailTrigger>
  )

  const grid = (
    <div
      className={
        compact
          ? 'grid grid-cols-[12px_minmax(0,1fr)] items-center gap-x-1.5 gap-y-1 font-mono text-xs leading-none font-medium tabular-nums'
          : 'grid flex-1 grid-cols-[12px_1fr] items-center gap-x-1.5 gap-y-1 font-mono text-xs leading-none font-medium tabular-nums'
      }
    >
      <ArrowDown
        className='size-3 text-emerald-600/80 dark:text-emerald-400/80'
        aria-hidden='true'
      />
      <span
        className={
          compact
            ? 'text-emerald-600 dark:text-emerald-400'
            : 'text-right text-emerald-600 dark:text-emerald-400'
        }
        title={t('usage.input')}
      >
        {formatCompact(td.inputTokens, i18n.language)}
      </span>
      <ArrowUp
        className='size-3 text-sky-600/80 dark:text-sky-400/80'
        aria-hidden='true'
      />
      <span
        className={
          compact
            ? 'text-sky-600 dark:text-sky-400'
            : 'text-right text-sky-600 dark:text-sky-400'
        }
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
            className={
              compact
                ? 'text-[11px] text-muted-foreground'
                : 'text-right text-[11px] text-muted-foreground'
            }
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
      <div className='space-y-1.5'>
        <div className='flex h-5 items-center justify-between gap-1'>
          <span className='text-[10px] font-medium text-muted-foreground'>
            Token
          </span>
          {detail}
        </div>
        {grid}
      </div>
    )
  }

  return (
    <div className='flex w-[124px] items-center justify-between gap-2'>
      {grid}
      {detail}
    </div>
  )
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
        <div className='flex h-5 items-center justify-between'>
          <span className='text-[10px] font-medium text-muted-foreground'>
            {t('usage.billing')}
          </span>
        </div>
        <div className='font-mono text-xs text-muted-foreground/50'>—</div>
      </div>
    ) : (
      <div className='w-[112px] pr-8 text-right font-mono text-xs text-muted-foreground/50'>
        —
      </div>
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

  const amountNode = (
    <div
      className={
        compact
          ? 'space-y-0.5 text-left font-mono leading-none tabular-nums'
          : 'flex-1 space-y-0.5 text-right font-mono leading-none tabular-nums'
      }
    >
      <div className='text-xs font-semibold text-emerald-600 dark:text-emerald-400'>
        {hasRetail ? retailText : (billing?.totalAmountDisplay ?? retailText)}
      </div>
      {billing && hasRetail && (
        <div className='text-[10px] text-muted-foreground'>
          {billing.totalAmountDisplay}
        </div>
      )}
    </div>
  )

  const detail = billing ? (
    <DetailTrigger label='费用明细' title='费用明细' widthClass='w-72'>
      <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
        <div className='flex items-center justify-between gap-3'>
          <dt>输入费用</dt>
          <dd className='font-mono font-bold text-foreground'>
            {billing.inputAmountDisplay}
          </dd>
        </div>
        <div className='flex items-center justify-between gap-3'>
          <dt>输出费用</dt>
          <dd className='font-mono font-bold text-foreground'>
            {billing.outputAmountDisplay}
          </dd>
        </div>
        <div className='flex items-center justify-between gap-3'>
          <dt>输入单价</dt>
          <dd className='font-mono font-semibold text-sky-600 dark:text-sky-400'>
            {billing.inputPriceDisplay}
          </dd>
        </div>
        <div className='flex items-center justify-between gap-3'>
          <dt>输出单价</dt>
          <dd className='font-mono font-semibold text-violet-600 dark:text-violet-400'>
            {billing.outputPriceDisplay}
          </dd>
        </div>
        <div className='flex items-center justify-between gap-3'>
          <dt>缓存读取费用</dt>
          <dd className='font-mono font-bold text-foreground'>
            {billing.cacheReadAmountDisplay}
          </dd>
        </div>
        {hasCacheWrite && (
          <div className='flex items-center justify-between gap-3'>
            <dt>缓存写入费用</dt>
            <dd className='font-mono font-bold text-foreground'>
              {billing.cacheWriteAmountDisplay}
            </dd>
          </div>
        )}
      </dl>

      <dl className='space-y-1.5 border-t pt-2.5 text-muted-foreground tabular-nums'>
        <div className='flex items-center justify-between gap-3'>
          <dt>服务档位</dt>
          <dd className='font-mono font-bold text-cyan-600 dark:text-cyan-400'>
            {billing.serviceTierDisplay}
          </dd>
        </div>
        <div className='flex items-center justify-between gap-3'>
          <dt>倍率</dt>
          <dd className='font-mono font-bold text-blue-600 dark:text-blue-400'>
            {userMultiplier}
          </dd>
        </div>
        <div className='flex items-center justify-between gap-3'>
          <dt>原始</dt>
          <dd className='font-mono font-bold text-foreground'>
            {billing.standardAmountDisplay}
          </dd>
        </div>
        <div className='flex items-center justify-between gap-3'>
          <dt>用户扣费</dt>
          <dd className='font-mono font-bold text-emerald-600 dark:text-emerald-400'>
            {retailText}
          </dd>
        </div>
      </dl>

      <dl className='space-y-1.5 border-t pt-2.5 text-muted-foreground tabular-nums'>
        <div className='flex items-center justify-between gap-3'>
          <dt>账号倍率</dt>
          <dd className='font-mono font-bold text-blue-600 dark:text-blue-400'>
            {billing.multiplierDisplay}
          </dd>
        </div>
        <div className='flex items-center justify-between gap-3'>
          <dt>账号计费</dt>
          <dd className='font-mono font-bold text-emerald-600 dark:text-emerald-400'>
            {billing.totalAmountDisplay}
          </dd>
        </div>
      </dl>
    </DetailTrigger>
  ) : null

  if (compact) {
    return (
      <div className='space-y-1.5'>
        <div className='flex h-5 items-center justify-between gap-1'>
          <span className='text-[10px] font-medium text-muted-foreground'>
            {t('usage.billing')}
          </span>
          {detail}
        </div>
        {amountNode}
      </div>
    )
  }

  return (
    <div className='flex w-[112px] items-center justify-between gap-2'>
      {amountNode}
      {detail ?? <span className='size-6 shrink-0' aria-hidden='true' />}
    </div>
  )
}

export function UsageLatencyCell({
  record,
  compact = false,
}: {
  record: UsageRecord
  compact?: boolean
}) {
  const { t, i18n } = useTranslation()
  const ld = record.latencyDetails
  const tps = computeThroughput(record)
  const tpsDisplay =
    tps != null
      ? `${new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 1 }).format(tps)} t/s`
      : null
  const hasAny =
    record.firstTokenLatencyMs != null ||
    record.latencyMs != null ||
    tpsDisplay != null

  if (!hasAny) {
    return compact ? (
      <div className='space-y-1.5'>
        <div className='flex h-5 items-center justify-between'>
          <span className='text-[10px] font-medium text-muted-foreground'>
            {t('usage.latency')}
          </span>
        </div>
        <div className='font-mono text-xs text-muted-foreground/50'>—</div>
      </div>
    ) : (
      <div className='w-[144px] pr-8 text-right font-mono text-xs text-muted-foreground/50'>
        —
      </div>
    )
  }

  const upstreamRows = [
    ['上游响应头耗时', ld.upstreamHeadersMs],
    ['上游首事件耗时', ld.firstEventMs],
    ['首字耗时 (TTFT)', record.firstTokenLatencyMs ?? undefined],
    ['上游完整响应', ld.upstreamResponseMs],
    ['请求总耗时', record.latencyMs ?? undefined],
  ].filter(([, v]) => v != null) as [string, number][]

  const grid = (
    <div
      className={
        compact
          ? 'grid grid-cols-[2rem_minmax(0,1fr)] items-baseline gap-x-1 gap-y-1 font-mono text-[11px] leading-none font-medium tabular-nums'
          : 'grid flex-1 grid-cols-[2.25rem_1fr] items-baseline gap-x-1.5 gap-y-1 font-mono text-xs leading-none font-medium tabular-nums'
      }
    >
      <span className='text-[10px] font-normal text-muted-foreground'>
        TTFT
      </span>
      <span
        className={`text-right ${latencyTone(record.firstTokenLatencyMs, true)}`}
      >
        {formatDuration(record.firstTokenLatencyMs, i18n.language)}
      </span>
      <span className='text-[10px] font-normal text-muted-foreground'>
        总计
      </span>
      <span className={`text-right ${latencyTone(record.latencyMs, false)}`}>
        {formatDuration(record.latencyMs, i18n.language)}
      </span>
      {tpsDisplay && (
        <>
          <span className='text-[10px] font-normal text-muted-foreground'>
            速率
          </span>
          <span className='text-right text-violet-600 dark:text-violet-400'>
            {tpsDisplay}
          </span>
        </>
      )}
    </div>
  )

  const detail = (
    <DetailTrigger
      label={t('usage.latencyBreakdown')}
      title='延迟明细'
      widthClass='w-72'
    >
      <div className='space-y-1.5'>
        <p className='text-[11px] font-semibold text-foreground'>
          请求入栈与排队
        </p>
        <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
          <div className='flex items-center justify-between gap-3'>
            <dt>请求入栈时间</dt>
            <dd className='font-mono font-medium text-foreground'>
              {record.createdAtDisplay || '—'}
            </dd>
          </div>
          <div className='flex items-center justify-between gap-3'>
            <dt>准入判定耗时</dt>
            <dd className='font-mono font-medium text-foreground'>
              {formatDuration(ld.admissionDecisionMs, i18n.language)}
            </dd>
          </div>
          <div className='flex items-center justify-between gap-3'>
            <dt>排队等待时间</dt>
            <dd className='font-mono font-medium text-foreground'>
              {formatDuration(ld.accountSelectionWaitMs, i18n.language)}
            </dd>
          </div>
          {ld.transportDecisionWaitMs != null && (
            <div className='flex items-center justify-between gap-3'>
              <dt>传输通道等待</dt>
              <dd className='font-mono font-medium text-foreground'>
                {formatDuration(ld.transportDecisionWaitMs, i18n.language)}
              </dd>
            </div>
          )}
          {ld.wsConnectMs != null && (
            <div className='flex items-center justify-between gap-3'>
              <dt>WS 建连耗时</dt>
              <dd className='font-mono font-medium text-foreground'>
                {formatDuration(ld.wsConnectMs, i18n.language)}
              </dd>
            </div>
          )}
        </dl>
      </div>

      {upstreamRows.length > 0 && (
        <div className='space-y-1.5 border-t pt-2.5'>
          <p className='text-[11px] font-semibold text-foreground'>
            上游响应耗时
          </p>
          <dl className='space-y-1.5 text-muted-foreground tabular-nums'>
            {upstreamRows.map(([label, value]) => (
              <div
                key={label}
                className='flex items-center justify-between gap-3'
              >
                <dt>{label}</dt>
                <dd className='font-mono font-semibold text-foreground'>
                  {formatDuration(value, i18n.language)}
                </dd>
              </div>
            ))}
          </dl>
        </div>
      )}

      {tpsDisplay && (
        <div className='flex items-center justify-between border-t pt-2.5 tabular-nums'>
          <span className='text-muted-foreground'>输出速率</span>
          <span className='font-mono font-bold text-violet-600 dark:text-violet-400'>
            {tpsDisplay}
          </span>
        </div>
      )}
    </DetailTrigger>
  )

  if (compact) {
    return (
      <div className='space-y-1.5'>
        <div className='flex h-5 items-center justify-between gap-1'>
          <span className='text-[10px] font-medium text-muted-foreground'>
            {t('usage.latency')}
          </span>
          {detail}
        </div>
        {grid}
      </div>
    )
  }

  return (
    <div className='flex w-[144px] items-center justify-between gap-2'>
      {grid}
      {detail}
    </div>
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
