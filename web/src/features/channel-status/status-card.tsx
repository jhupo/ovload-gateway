import { useState } from 'react'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { ConfigurationSection } from '@/components/configuration-section'
import type { StatusGroup, StatusWindow } from './data'
import { HealthBadge, QualityBadge } from './health'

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

const barTone = {
  healthy:
    'bg-emerald-500 hover:bg-emerald-600 dark:bg-emerald-500/85 dark:hover:bg-emerald-400',
  degraded:
    'bg-amber-500 hover:bg-amber-600 dark:bg-amber-500/85 dark:hover:bg-amber-400',
  down: 'bg-rose-500 hover:bg-rose-600 dark:bg-destructive/85 dark:hover:bg-destructive',
  paused:
    'bg-slate-400/75 hover:bg-slate-500 dark:bg-slate-500/50 dark:hover:bg-slate-400/75',
  empty:
    'bg-slate-300 hover:bg-slate-400 dark:bg-slate-600/45 dark:hover:bg-slate-500/75',
} as const

const dotTone = {
  healthy: 'bg-emerald-500',
  degraded: 'bg-amber-500',
  down: 'bg-rose-500 dark:bg-destructive',
  paused: 'bg-slate-400 dark:bg-slate-500',
  empty: 'bg-slate-400 dark:bg-slate-500',
} as const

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
  const [hovered, setHovered] = useState<number | null>(null)

  const hoveredBucket =
    hovered !== null ? (group.history[hovered] ?? null) : null
  const totalBars = group.history.length
  const dense = totalBars > 36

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

  const metricValues: Record<
    'cacheRate' | 'availability' | 'firstToken',
    { text: string; empty: boolean }
  > = {
    cacheRate: {
      text: fmtPct(group.cacheRate),
      empty: group.cacheRate === null,
    },
    availability: {
      text: fmtPct(group.availability),
      empty: group.availability === null,
    },
    firstToken: {
      text: fmtMs(group.firstTokenMs),
      empty: group.firstTokenMs === null,
    },
  }

  const tooltipAlignClass = (() => {
    if (hovered === null || totalBars <= 1) return 'left-1/2 -translate-x-1/2'
    const ratio = hovered / (totalBars - 1)
    if (ratio <= 0.28) return 'left-0'
    if (ratio >= 0.72) return 'right-0'
    return 'left-1/2 -translate-x-1/2'
  })()

  return (
    <motion.div
      initial={reducedMotion ? false : { opacity: 0, y: 8 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{
        duration: 0.24,
        delay: Math.min(index * 0.04, 0.24),
        ease: [0.22, 1, 0.36, 1],
      }}
      className='h-full min-w-0 wrap-anywhere'
    >
      <ConfigurationSection
        title={group.name}
        action={
          <div className='flex flex-wrap items-center justify-end gap-1.5'>
            {group.enabled && group.quality && (
              <QualityBadge quality={group.quality} />
            )}
            <HealthBadge health={group.health} />
          </div>
        }
        className='group h-full transition-[border-color,box-shadow] duration-150 hover:border-foreground/15 hover:shadow-md'
      >
        <dl className='grid grid-cols-3 gap-3 px-1 pt-0.5'>
          {(['cacheRate', 'availability', 'firstToken'] as const).map(
            (key, idx) => {
              const metric = metricValues[key]
              return (
                <div
                  key={key}
                  className={cn(
                    'min-w-0',
                    idx === 1 && 'text-center',
                    idx === 2 && 'text-right'
                  )}
                >
                  <dt className='text-[11px] font-medium text-muted-foreground'>
                    {t(`channelStatus.${key}`)}
                  </dt>
                  <dd
                    className={cn(
                      'mt-1 text-xl font-semibold tracking-tight tabular-nums transition-colors duration-150',
                      metric.empty && 'text-muted-foreground',
                      !metric.empty &&
                        key === 'availability' &&
                        group.enabled &&
                        group.health === 'healthy' &&
                        'text-emerald-600 dark:text-emerald-400',
                      !metric.empty &&
                        key === 'availability' &&
                        group.enabled &&
                        group.health === 'warning' &&
                        'text-amber-600 dark:text-amber-400',
                      !metric.empty &&
                        key === 'availability' &&
                        group.enabled &&
                        group.health === 'critical' &&
                        'text-destructive'
                    )}
                  >
                    {metric.text}
                  </dd>
                </div>
              )
            }
          )}
        </dl>

        <div className='border-t border-border pt-3.5'>
          <div className='mb-2 flex items-center justify-between gap-2 text-[11px] text-muted-foreground'>
            <span>{t('channelStatus.intervals', { count: totalBars })}</span>
            <span>{t(`channelStatus.windows.${window}`)}</span>
          </div>

          {totalBars > 0 && (
            <div className='relative' onMouseLeave={() => setHovered(null)}>
              <AnimatePresence>
                {hoveredBucket && (
                  <motion.div
                    key='bucket-tooltip'
                    role='tooltip'
                    initial={
                      reducedMotion
                        ? { opacity: 1 }
                        : { opacity: 0, y: 4, scale: 0.97 }
                    }
                    animate={{ opacity: 1, y: 0, scale: 1 }}
                    exit={
                      reducedMotion
                        ? { opacity: 0 }
                        : { opacity: 0, y: 2, scale: 0.98 }
                    }
                    transition={{ duration: 0.14, ease: [0.22, 1, 0.36, 1] }}
                    className={cn(
                      'pointer-events-none absolute bottom-full z-30 mb-2.5 w-max min-w-52 max-w-68 rounded-lg border border-border bg-popover px-3 py-2.5 text-xs text-popover-foreground shadow-lg',
                      tooltipAlignClass
                    )}
                  >
                    <div className='flex items-center justify-between gap-4 border-b border-border pb-1.5'>
                      <span className='inline-flex items-center gap-1.5 font-medium tabular-nums'>
                        <span
                          aria-hidden
                          className={cn(
                            'size-2 shrink-0 rounded-full',
                            dotTone[hoveredBucket.status]
                          )}
                        />
                        {formatBucketTime(hoveredBucket.bucket, i18n.language)}
                      </span>
                      <span className='rounded bg-muted px-1.5 py-0.5 text-[11px] font-medium text-muted-foreground'>
                        {t(`channelStatus.bucketStatus.${hoveredBucket.status}`)}
                      </span>
                    </div>
                    <dl className='mt-2 grid grid-cols-3 gap-3 tabular-nums'>
                      <div>
                        <dt className='text-[10px] text-muted-foreground'>
                          {t('channelStatus.availability')}
                        </dt>
                        <dd className='mt-0.5 font-semibold'>
                          {fmtPct(hoveredBucket.availability)}
                        </dd>
                      </div>
                      <div className='text-center'>
                        <dt className='text-[10px] text-muted-foreground'>
                          {t('channelStatus.cacheRate')}
                        </dt>
                        <dd className='mt-0.5 font-semibold'>
                          {fmtPct(hoveredBucket.cacheRate)}
                        </dd>
                      </div>
                      <div className='text-right'>
                        <dt className='text-[10px] text-muted-foreground'>
                          {t('channelStatus.firstToken')}
                        </dt>
                        <dd className='mt-0.5 font-semibold'>
                          {fmtMs(hoveredBucket.firstTokenMs)}
                        </dd>
                      </div>
                    </dl>
                  </motion.div>
                )}
              </AnimatePresence>

              <div
                role='list'
                aria-label={t('channelStatus.intervals', { count: totalBars })}
                className={cn(
                  'flex h-8 items-center py-0.5',
                  dense ? 'gap-[2px]' : 'gap-[3px]'
                )}
              >
                {group.history.map((item, i) => {
                  const isActive = hovered === i
                  const isDimmed = hovered !== null && !isActive
                  const barLabel = `${formatBucketTime(item.bucket, i18n.language)} · ${t(`channelStatus.bucketStatus.${item.status}`)}`
                  return (
                    <button
                      key={item.bucket}
                      type='button'
                      role='listitem'
                      aria-label={barLabel}
                      onMouseEnter={() => setHovered(i)}
                      onFocus={() => setHovered(i)}
                      onBlur={() =>
                        setHovered((current) => (current === i ? null : current))
                      }
                      className={cn(
                        'h-6 min-w-0 flex-1 cursor-pointer rounded-[3px] border-0 outline-none transition-[transform,opacity,background-color] duration-150 ease-out focus-visible:brightness-90 dark:focus-visible:brightness-125',
                        barTone[item.status],
                        isActive && 'opacity-100 motion-safe:scale-y-[1.18]',
                        isDimmed && 'opacity-45'
                      )}
                    />
                  )
                })}
              </div>
            </div>
          )}

          <div className='mt-2 flex items-center justify-between text-[11px] text-muted-foreground'>
            <span>{t(`channelStatus.starts.${window}`)}</span>
            <span>{t('channelStatus.now')}</span>
          </div>
        </div>
      </ConfigurationSection>
    </motion.div>
  )
}
