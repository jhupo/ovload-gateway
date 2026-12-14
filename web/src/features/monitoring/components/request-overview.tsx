import { CircleAlert, CloudAlert, Gauge, Info, ShieldCheck } from 'lucide-react'
import { Card } from '@/components/ui/card'
import { MetricContent, MetricFooter } from '@/components/metric-card'
import { useTranslation } from 'react-i18next'
import type { MonitoringSnapshot } from '@/api/monitoring'
import type { UsageSummary } from '@/api/observability'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog'

export function RequestOverview({
  data,
  snapshot,
}: {
  data: UsageSummary | undefined
  snapshot?: MonitoringSnapshot
}) {
  const { t, i18n } = useTranslation()
  const points = snapshot?.points ?? []
  const firstMeasured = points.filter((point) => point.firstTokenMs !== null)
  const firstRequests = firstMeasured.reduce(
    (sum, point) => sum + point.firstTokenSamples,
    0
  )
  const firstToken = firstRequests
    ? `${new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 0 }).format(firstMeasured.reduce((sum, point) => sum + point.firstTokenMs! * point.firstTokenSamples, 0) / firstRequests)} ms`
    : null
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

  const cards = [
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
      ] as const,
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
      ] as const,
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
      ] as const,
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
      ] as const,
    },
  ]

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
              <Dialog>
                <DialogTrigger asChild>
                  <Button
                    type='button'
                    variant='ghost'
                    size='xs'
                    className="relative size-7 shrink-0 touch-manipulation p-0 text-[11px] text-muted-foreground before:absolute before:-inset-x-1.5 before:-inset-y-2 before:content-[''] sm:w-auto sm:px-2 sm:text-xs"
                    aria-label={`${t('monitoring.requests.details')}: ${label}`}
                  >
                    <Info className='size-3.5 sm:hidden' aria-hidden />
                    <span className='hidden sm:inline'>{t('monitoring.requests.details')}</span>
                  </Button>
                </DialogTrigger>
                <DialogContent className='sm:max-w-md'>
                  <DialogHeader>
                    <DialogTitle>{label}</DialogTitle>
                    <DialogDescription className='sr-only'>
                      {t('monitoring.requests.detailDescription')}
                    </DialogDescription>
                  </DialogHeader>
                  <dl className='grid grid-cols-2 gap-x-6 gap-y-3 rounded-lg border bg-muted/20 p-4 text-sm'>
                    {rows.map(([title, detail]) => (
                      <div key={title}>
                        <dt className='text-xs text-muted-foreground'>
                          {title}
                        </dt>
                        <dd className='mt-1 font-mono font-semibold tabular-nums'>
                          {detail}
                        </dd>
                      </div>
                    ))}
                  </dl>
                </DialogContent>
              </Dialog>
            </div>
            <div className='sm:mt-3'>
              <MetricFooter rows={rows} />
            </div>
          </Card>
        ))}
      </div>
    </section>
  )
}
