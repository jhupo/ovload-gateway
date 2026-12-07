import { CircleAlert, CloudAlert, Gauge, ShieldCheck } from 'lucide-react'
import { motion } from 'motion/react'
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
      ],
    },
    {
      key: 'request-errors',
      icon: CircleAlert,
      tone: 'bg-rose-500/10 text-rose-600 dark:bg-rose-500/15 dark:text-rose-400',
      label: t('monitoring.requests.requestErrorsShort'),
      value: failureRate === null ? null : `${number(failureRate)}%`,
      progress: null,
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
      progress: null,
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
      progress: null,
      rows: [
        [t('usage.attempts'), number(data?.attempts.attemptCount)],
        [
          t('monitoring.requests.rateLimits'),
          number(data?.attempts.rateLimitedCount),
        ],
      ],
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
        {cards.map(({ key, icon: Icon, tone, label, value, rows }, idx) => (
          <motion.article
            key={key}
            data-testid='request-metric'
            data-kind={key}
            initial={{ opacity: 0, y: 10 }}
            animate={{ opacity: 1, y: 0 }}
            transition={{ duration: 0.24, delay: idx * 0.04, ease: [0.22, 1, 0.36, 1] }}
            className='group flex min-w-0 flex-col rounded-xl border border-border/70 bg-card p-3 shadow-xs transition-all duration-200 hover:-translate-y-0.5 hover:border-border hover:shadow-md sm:p-4'
          >
            <div className='flex items-start justify-between gap-1 sm:gap-2'>
              <div className='flex min-w-0 items-center gap-1.5 sm:gap-2.5'>
                <span
                  className={`flex size-6 shrink-0 items-center justify-center rounded-lg transition-transform duration-200 group-hover:scale-105 sm:size-8 ${tone}`}
                >
                  <Icon aria-hidden className='size-3.5 sm:size-4' />
                </span>
                <div className='min-w-0'>
                  <h3 className='truncate text-[11px] font-medium text-muted-foreground sm:text-xs'>
                    {label}
                  </h3>
                  <strong
                    className={`mt-0.5 block font-mono text-lg leading-tight font-bold whitespace-nowrap tabular-nums sm:text-2xl ${value === null ? 'text-muted-foreground/60' : 'text-foreground'}`}
                  >
                    {value ?? '—'}
                  </strong>
                </div>
              </div>
              <Dialog>
                <DialogTrigger asChild>
                  <Button
                    type='button'
                    variant='ghost'
                    size='xs'
                    className="relative h-6 shrink-0 touch-manipulation px-1.5 text-[11px] text-muted-foreground before:absolute before:-inset-x-1.5 before:-inset-y-2 before:content-[''] sm:h-7 sm:px-2 sm:text-xs"
                    aria-label={`${t('monitoring.requests.details')}: ${label}`}
                  >
                    {t('monitoring.requests.details')}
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
            <dl className='mt-2.5 flex flex-col gap-1 border-t pt-2 text-[11px] sm:mt-3 sm:flex-row sm:items-center sm:justify-between sm:gap-2 sm:pt-2.5 sm:text-xs'>
              {rows.map(([title, detail]) => (
                <div
                  key={title}
                  className='flex min-w-0 items-baseline justify-between gap-1 whitespace-nowrap sm:justify-start sm:gap-1.5'
                >
                  <dt className='truncate text-muted-foreground'>{title}</dt>
                  <dd className='shrink-0 font-mono font-semibold text-foreground tabular-nums'>
                    {detail}
                  </dd>
                </div>
              ))}
            </dl>
          </motion.article>
        ))}
      </div>
    </section>
  )
}
