import { memo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { CircleAlert, CloudAlert, Gauge, Info, ShieldCheck } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { observability, type UsageSummary } from '@/api/observability'
import { useIdentitySession } from '@/stores/identity-session'
import { accountProviderLabel } from '@/lib/upstream-platforms'
import { Card } from '@/components/ui/card'
import { MetricContent, MetricFooter } from '@/components/metric-card'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { QueryState } from '@/components/query-state'

type CardKey = 'success' | 'request-errors' | 'firstByte' | 'upstream-errors'

function formatMs(value: number | null | undefined, locale: string) {
  if (value == null || !Number.isFinite(value)) return '—'
  const fmt = new Intl.NumberFormat(locale, {
    maximumFractionDigits: value >= 1000 ? 2 : 0,
  })
  return value >= 1000 ? `${fmt.format(value / 1000)} s` : `${fmt.format(value)} ms`
}

export const RequestOverview = memo(function RequestOverview({
  data,
  rangeParams,
}: {
  data: UsageSummary | undefined
  rangeParams: URLSearchParams
}) {
  const { t, i18n } = useTranslation()
  const [openKey, setOpenKey] = useState<CardKey | null>(null)
  const sessionId = useIdentitySession((state) => state.session?.id)
  const number = (value: number | undefined) =>
    value === undefined
      ? '—'
      : new Intl.NumberFormat(i18n.language, {
          maximumFractionDigits: 2,
        }).format(value)
  const total = data?.logicalRequests.requestCount
  const successRate = total
    ? (data!.logicalRequests.successCount / total) * 100
    : null
  const failureRate = total
    ? (data!.logicalRequests.failureCount / total) * 100
    : null
  const firstToken = data?.averageFirstTokenMs ?? null

  const cards: {
    key: CardKey
    icon: typeof ShieldCheck
    tone: string
    label: string
    value: string | null
    rows: readonly (readonly [string, string])[]
  }[] = [
    {
      key: 'success',
      icon: ShieldCheck,
      tone: 'bg-emerald-500/10 text-emerald-600 dark:bg-emerald-500/15 dark:text-emerald-400',
      label: t('dashboard.success'),
      value: successRate === null ? null : `${number(successRate)}%`,
      rows: [
        [
          t('adminObservability.successfulRequests'),
          number(data?.logicalRequests.successCount),
        ],
        [t('usage.requests'), number(total)],
      ],
    },
    {
      key: 'request-errors',
      icon: CircleAlert,
      tone: 'bg-rose-500/10 text-rose-600 dark:bg-rose-500/15 dark:text-rose-400',
      label: t('monitoring.requests.requestErrorsShort'),
      value: failureRate === null ? null : `${number(failureRate)}%`,
      rows: [
        [
          t('adminObservability.failedRequests'),
          number(data?.logicalRequests.failureCount),
        ],
        [
          t('usage.callerError'),
          number(data?.logicalRequests.callerErrorCount),
        ],
      ],
    },
    {
      key: 'firstByte',
      icon: Gauge,
      tone: 'bg-cyan-500/10 text-cyan-600 dark:bg-cyan-500/15 dark:text-cyan-400',
      label: t('monitoring.requests.firstByte'),
      value: firstToken,
      rows: [
        [t('usage.averageDuration'), data?.averageLatencyMs ?? '—'],
        [t('usage.cancelled'), number(data?.logicalRequests.cancelledCount)],
      ],
    },
    {
      key: 'upstream-errors',
      icon: CloudAlert,
      tone: 'bg-amber-500/10 text-amber-600 dark:bg-amber-500/15 dark:text-amber-400',
      label: t('monitoring.requests.upstreamErrorsShort'),
      value: number(data?.attempts.failureCount),
      rows: [
        [t('usage.attempts'), number(data?.attempts.attemptCount)],
        [
          t('monitoring.requests.rateLimits'),
          number(data?.attempts.rateLimitedCount),
        ],
      ],
    },
  ]

  const activeCard = cards.find((card) => card.key === openKey)

  return (
    <section
      data-testid='request-overview'
      aria-labelledby='request-overview-title'
      className='min-w-0'
    >
      <h2 id='request-overview-title' className='sr-only'>
        {t('monitoring.requests.title')}
      </h2>
      <div className='grid grid-cols-2 gap-2.5 sm:gap-3 xl:grid-cols-4'>
        {cards.map(({ key, icon: Icon, tone, label, value, rows }) => (
          <Card
            key={key}
            effect='reveal'
            data-testid='request-metric'
            data-kind={key}
            className='min-w-0 gap-1.5 p-2 shadow-xs sm:p-4'
          >
            <div className='flex items-start justify-between gap-1 sm:gap-2'>
              <dl className='min-w-0 flex-1 max-sm:[&>dt]:gap-1 max-sm:[&>dt]:text-xs max-sm:[&>dt>span:first-child]:hidden'>
                <MetricContent label={label} icon={<Icon />} iconClassName={tone} value={value ?? '—'} />
              </dl>
              <Button
                type='button'
                variant='ghost'
                size='xs'
                className="relative size-7 shrink-0 touch-manipulation p-0 text-[11px] text-muted-foreground before:absolute before:-inset-x-1.5 before:-inset-y-2 before:content-[''] sm:w-auto sm:px-2 sm:text-xs"
                aria-label={`${t('monitoring.requests.details')}: ${label}`}
                onClick={() => setOpenKey(key)}
              >
                <Info className='size-3.5 sm:hidden' aria-hidden />
                <span className='hidden sm:inline'>{t('monitoring.requests.details')}</span>
              </Button>
            </div>
            <div className='sm:mt-3'>
              <MetricFooter rows={rows} />
            </div>
          </Card>
        ))}
      </div>
      <Dialog open={openKey !== null} onOpenChange={(open) => !open && setOpenKey(null)}>
        {activeCard && (
          <RequestDetailDialogContent
            cardKey={activeCard.key}
            title={activeCard.label}
            data={data}
            rangeParams={rangeParams}
            sessionId={sessionId}
            onClose={() => setOpenKey(null)}
          />
        )}
      </Dialog>
    </section>
  )
})

function RequestDetailDialogContent({
  cardKey,
  title,
  data,
  rangeParams,
  sessionId,
  onClose,
}: {
  cardKey: CardKey
  title: string
  data: UsageSummary | undefined
  rangeParams: URLSearchParams
  sessionId: string | undefined
  onClose: () => void
}) {
  const { t, i18n } = useTranslation()
  const queryKeyBase = rangeParams.toString()
  const overview = useQuery({
    queryKey: ['admin-observability', sessionId, 'monitoring-detail-overview', queryKeyBase],
    queryFn: ({ signal }) => observability.insightsOverview(new URLSearchParams(queryKeyBase), signal),
    enabled: !!sessionId && (cardKey === 'success' || cardKey === 'firstByte'),
    retry: false,
  })
  const diagDimension = cardKey === 'success' ? 'provider' : cardKey === 'request-errors' ? 'failureClass' : null
  const diagnostics = useQuery({
    queryKey: ['admin-observability', sessionId, 'monitoring-detail-diag', diagDimension, queryKeyBase],
    queryFn: ({ signal }) => {
      const p = new URLSearchParams(queryKeyBase)
      p.set('dimension', diagDimension!)
      return observability.insightsDiagnostics(p, signal)
    },
    enabled: !!sessionId && diagDimension !== null,
    retry: false,
  })
  const n = (value: number | null | undefined) =>
    value == null
      ? '—'
      : new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 }).format(value)
  const pct = (value: number | null | undefined) =>
    value == null ? '—' : `${n(value * 100)}%`

  const logical = data?.logicalRequests
  const attempts = data?.attempts
  const serviceFailures = logical
    ? Math.max(0, logical.failureCount - logical.callerErrorCount)
    : undefined
  const retries =
    logical && attempts
      ? Math.max(0, attempts.attemptCount - logical.requestCount)
      : undefined

  let metrics: [string, string][]
  if (cardKey === 'success') {
    metrics = [
      [t('monitoring.requests.sla'), pct(overview.data?.health.successRate)],
      [t('monitoring.requests.completionRate'), pct(overview.data?.health.completionRate)],
      [t('usage.requests'), n(logical?.requestCount)],
      [t('adminObservability.successfulRequests'), n(logical?.successCount)],
      [t('monitoring.requests.serviceFailures'), n(serviceFailures)],
      [t('usage.callerError'), n(logical?.callerErrorCount)],
      [t('usage.incomplete'), n(logical?.incompleteCount)],
      [t('usage.cancelled'), n(logical?.cancelledCount)],
    ]
  } else if (cardKey === 'request-errors') {
    metrics = [
      [t('adminObservability.failedRequests'), n(logical?.failureCount)],
      [t('monitoring.requests.serviceFailures'), n(serviceFailures)],
      [t('usage.callerError'), n(logical?.callerErrorCount)],
      [t('usage.incomplete'), n(logical?.incompleteCount)],
    ]
  } else if (cardKey === 'firstByte') {
    const perf = overview.data?.performance
    metrics = [
      [`${t('monitoring.requests.firstByte')} · ${t('monitoring.requests.average')}`, data?.averageFirstTokenMs ?? '—'],
      [`${t('monitoring.requests.firstByte')} · P50`, formatMs(perf?.firstTokenP50Ms, i18n.language)],
      [`${t('monitoring.requests.firstByte')} · P95`, formatMs(perf?.firstTokenP95Ms, i18n.language)],
      [`${t('monitoring.requests.firstByte')} · P99`, formatMs(perf?.firstTokenP99Ms, i18n.language)],
      [t('usage.averageDuration'), data?.averageLatencyMs ?? '—'],
      [`${t('dashboard.trendLatency')} · P50`, formatMs(perf?.latencyP50Ms, i18n.language)],
      [`${t('dashboard.trendLatency')} · P95`, formatMs(perf?.latencyP95Ms, i18n.language)],
      [`${t('dashboard.trendLatency')} · P99`, formatMs(perf?.latencyP99Ms, i18n.language)],
    ]
  } else {
    metrics = [
      [t('usage.attempts'), n(attempts?.attemptCount)],
      [t('monitoring.requests.retries'), n(retries)],
      [t('adminObservability.successfulRequests'), n(attempts?.successCount)],
      [t('adminObservability.failedRequests'), n(attempts?.failureCount)],
      [t('monitoring.requests.rateLimits'), n(attempts?.rateLimitedCount)],
      [t('monitoring.requests.upstream5xx'), n(attempts?.provider5xxCount)],
      [t('monitoring.requests.authFailures'), n(attempts?.authFailureCount)],
      [t('usage.cancelled'), n(attempts?.cancelledCount)],
    ]
  }

  return (
    <DialogContent className='sm:max-w-lg'>
      <DialogHeader className='flex-row items-center justify-between gap-3 pe-6'>
        <DialogTitle>{title}</DialogTitle>
        <DialogDescription className='sr-only'>
          {t('monitoring.requests.detailDescription')}
        </DialogDescription>
        <Button asChild variant='outline' size='xs' onClick={onClose}>
          <Link to='/usage'>{t('monitoring.requests.viewUsage')}</Link>
        </Button>
      </DialogHeader>
      <dl className='grid grid-cols-2 gap-x-6 gap-y-3 rounded-lg border bg-muted/20 p-4 text-sm sm:grid-cols-4'>
        {metrics.map(([label, value]) => (
          <div key={label}>
            <dt className='text-xs text-muted-foreground'>{label}</dt>
            <dd className='mt-1 font-mono font-semibold tabular-nums'>{value}</dd>
          </div>
        ))}
      </dl>
      {diagDimension !== null && (
        <div className='space-y-2'>
          <h4 className='text-xs font-medium text-muted-foreground'>
            {t(
              cardKey === 'success'
                ? 'monitoring.requests.providerBreakdown'
                : 'monitoring.requests.failureBreakdown'
            )}
          </h4>
          {(diagnostics.isPending || diagnostics.isError) && (
            <QueryState
              error={diagnostics.error}
              retry={diagnostics.refetch}
              busy={diagnostics.isFetching}
            />
          )}
          {diagnostics.data && diagnostics.data.items.length === 0 && (
            <p className='text-xs text-muted-foreground'>{t('data_table.no_results')}</p>
          )}
          {diagnostics.data && diagnostics.data.items.length > 0 && (
            <ul className='max-h-56 divide-y overflow-y-auto rounded-lg border text-xs'>
              {diagnostics.data.items.slice(0, 8).map((item) => (
                <li key={item.key} className='flex items-center justify-between gap-3 px-3 py-2'>
                  <span className='min-w-0 truncate font-medium'>
                    {cardKey === 'success' ? accountProviderLabel(item.key, item.name) : item.name || item.key}
                  </span>
                  <span className='flex shrink-0 items-center gap-3 font-mono tabular-nums text-muted-foreground'>
                    <span>{n(item.requestCount)}</span>
                    <span>{pct(1 - item.errorRate)}</span>
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </DialogContent>
  )
}
