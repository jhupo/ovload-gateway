import { useState } from 'react'
import { motion, useReducedMotion } from 'motion/react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { ConfigurationSection } from '@/components/configuration-section'
import type { StatusGroup, StatusWindow } from './data'
import { HealthBadge } from './health'

function formatBucketTime(iso: string, locale: string) {
  const timestampMs = Date.parse(iso)
  if (!Number.isFinite(timestampMs)) return iso
  return new Intl.DateTimeFormat(locale, {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).format(new Date(timestampMs))
}

export function StatusCard({
  group,
  window,
  index = 0,
}: {
  group: StatusGroup
  window: StatusWindow
  index?: number
}) {
  const { t, i18n } = useTranslation()

  const reducedMotion = useReducedMotion()
  const [selection, setSelection] = useState<number | null>(null)
  const last = group.history.length - 1
  const selected = Math.min(selection ?? last, last)
  const bucket = group.history[selected]

  const fmtPct = (v: number | null) =>
    v === null
      ? '—'
      : `${new Intl.NumberFormat(i18n.language, { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(v)}%`
  const fmtMs = (v: number | null) =>
    v === null
      ? '—'
      : v >= 1000
        ? `${new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 1 }).format(v / 1000)}s`
        : `${Math.round(v)}ms`

  const metricValues: Record<string, string> = {
    cacheRate: fmtPct(group.cacheRate),
    availability: fmtPct(group.availability),
    firstToken: fmtMs(group.firstTokenMs),
  }

  return (
    <motion.div
      initial={reducedMotion ? false : { opacity: 0, y: 10 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{
        duration: 0.28,
        delay: Math.min(index * 0.04, 0.24),
        ease: [0.22, 1, 0.36, 1],
      }}
      className='h-full'
    >
      <ConfigurationSection
        title={group.name}
        action={<HealthBadge health={group.health} />}
        className='group h-full transition-all duration-200 motion-safe:hover:-translate-y-0.5 hover:border-primary/35 hover:shadow-md'
      >
        <dl className='grid grid-cols-3 gap-3 px-2 py-1 sm:px-4'>
          {(['cacheRate', 'availability', 'firstToken'] as const).map(
            (key, idx) => (
              <div
                key={key}
                className={cn(
                  'min-w-0',
                  idx === 1 && 'text-center',
                  idx === 2 && 'text-right'
                )}
              >
                <dt className='text-[11px] text-muted-foreground'>
                  {t(`channelStatus.${key}`)}
                </dt>
                <dd
                  className={cn(
                    'mt-1.5 text-xl font-semibold tabular-nums transition-colors duration-200',
                    key === 'availability' &&
                      group.enabled &&
                      group.health === 'healthy' &&
                      'text-emerald-600 dark:text-emerald-400',
                    key === 'availability' &&
                      group.enabled &&
                      group.health === 'warning' &&
                      'text-amber-600 dark:text-amber-400',
                    key === 'availability' &&
                      group.enabled &&
                      group.health === 'critical' &&
                      'text-destructive'
                  )}
                >
                  {metricValues[key]}
                </dd>
              </div>
            )
          )}
        </dl>
        <div>
          <div className='mb-2 flex items-center justify-between gap-2 text-[11px] text-muted-foreground'>
            <span>
              {t('channelStatus.intervals', { count: group.history.length })}
            </span>
            <span>{t(`channelStatus.windows.${window}`)}</span>
          </div>
          {bucket && (
            <>
              <div
                role='listbox'
                aria-label={t('channelStatus.intervals', {
                  count: group.history.length,
                })}
                className='flex h-5 items-center gap-1 rounded-xs'
              >
                {group.history.map((item, i) => {
                  const isSelected = i === selected
                  const barLabel = `${formatBucketTime(item.bucket, i18n.language)} · ${fmtPct(item.availability)}`
                  return (
                    <button
                      key={item.bucket}
                      type='button'
                      role='option'
                      aria-selected={isSelected}
                      aria-label={barLabel}
                      title={barLabel}
                      onMouseEnter={() => setSelection(i)}
                      onFocus={() => setSelection(i)}
                      onClick={() => setSelection(i)}
                      className={cn(
                        'h-3 min-w-0 flex-1 cursor-pointer rounded-xs transition-all duration-150 focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring motion-safe:hover:scale-y-125',
                        {
                          healthy: 'bg-emerald-500/85 hover:bg-emerald-500',
                          degraded: 'bg-amber-500/85 hover:bg-amber-500',
                          down: 'bg-destructive/85 hover:bg-destructive',
                          paused: 'bg-muted-foreground/35 hover:bg-muted-foreground/55',
                          empty: 'bg-muted-foreground/20 hover:bg-muted-foreground/35',
                        }[item.status],
                        isSelected && 'motion-safe:scale-y-125 ring-1 ring-foreground/40'
                      )}
                    />
                  )
                })}
              </div>
              <p className='mt-2 text-xs text-muted-foreground tabular-nums'>
                {formatBucketTime(bucket.bucket, i18n.language)} · {t('customerAccess.requestCount', { count: bucket.requests })} · {t('channelStatus.availability')} {fmtPct(bucket.availability)} · {t('channelStatus.cacheRate')} {fmtPct(bucket.cacheRate)} · {t('channelStatus.firstToken')} {fmtMs(bucket.firstTokenMs)}
              </p>
            </>
          )}
          <div className='mt-2 flex items-center justify-between text-[10px] tracking-wide text-muted-foreground uppercase'>
            <span>{t(`channelStatus.starts.${window}`)}</span>
            <span>{t('channelStatus.now')}</span>
          </div>
        </div>
      </ConfigurationSection>
    </motion.div>
  )
}
