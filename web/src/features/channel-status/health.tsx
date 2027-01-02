import { useTranslation } from 'react-i18next'
import type {
  ChannelGroupQuality,
  ChannelGroupQualityState,
} from '@/api/workspace-settings'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { cn } from '@/lib/utils'
import { Badge } from '@/components/ui/badge'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover'
import { healthStyles, type ChannelHealth } from './health-styles'

export function HealthBadge({
  health,
  className,
}: {
  health: ChannelHealth
  className?: string
}) {
  const { t } = useTranslation()
  return (
    <Badge
      variant='outline'
      className={cn(
        'gap-1.5 text-[11px]',
        healthStyles[health].badge,
        className
      )}
    >
      <span
        aria-hidden
        className={cn('size-1.5 rounded-full', healthStyles[health].bar)}
      />
      {t(
        health === 'unavailable'
          ? 'featureAvailability.unavailable'
          : `channelStatus.health.${health}`
      )}
    </Badge>
  )
}

const qualityBadgeClass: Record<ChannelGroupQualityState, string> = {
  normal: healthStyles.healthy.badge,
  suspected: healthStyles.warning.badge,
  partial: healthStyles.warning.badge,
  degraded: healthStyles.critical.badge,
}

export function QualityBadge({
  quality,
  className,
}: {
  quality: ChannelGroupQuality
  className?: string
}) {
  const { t, i18n } = useTranslation()
  const timezone = useSiteTimezone()
  const checkedAt = quality.checkedAt
    ? new Intl.DateTimeFormat(i18n.language, {
        dateStyle: 'short',
        timeStyle: 'short',
        timeZone: timezone,
      }).format(new Date(quality.checkedAt))
    : null
  const counts = (
    [
      ['normal', quality.normal],
      ['suspected', quality.suspected],
      ['degraded', quality.degraded],
    ] as const
  ).filter(([, count]) => count > 0)

  return (
    <Popover>
      <PopoverTrigger asChild>
        <Badge
          asChild
          variant='outline'
          className={cn(
            'cursor-pointer text-[11px]',
            qualityBadgeClass[quality.state],
            className
          )}
        >
          <button type='button'>
            {t(`channelStatus.qualityStates.${quality.state}`)}
          </button>
        </Badge>
      </PopoverTrigger>
      <PopoverContent align='end' className='w-56'>
        <dl className='grid gap-2 text-sm'>
          {counts.map(([key, count]) => (
            <div key={key} className='flex justify-between gap-3'>
              <dt className='text-muted-foreground'>
                {t(`channelStatus.qualityStates.${key}`)}
              </dt>
              <dd className='font-medium tabular-nums'>{count}</dd>
            </div>
          ))}
          {checkedAt && (
            <div className='flex justify-between gap-3'>
              <dt className='shrink-0 text-muted-foreground'>
                {t('channelStatus.checkedAt')}
              </dt>
              <dd className='min-w-0 text-end tabular-nums'>{checkedAt}</dd>
            </div>
          )}
        </dl>
      </PopoverContent>
    </Popover>
  )
}
