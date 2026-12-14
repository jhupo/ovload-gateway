import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'
import { Card } from '@/components/ui/card'

type MetricContentProps = {
  label: string
  value: ReactNode
  icon?: ReactNode
  iconClassName?: string
  testId?: string
}

export function MetricCard({
  detail,
  footer,
  reveal,
  ...content
}: MetricContentProps & { detail?: ReactNode; footer?: MetricRows; reveal?: boolean }) {
  return (
    <Card
      effect={reveal ? 'reveal' : undefined}
      className={cn('min-w-0 gap-1 p-3 sm:p-4', reveal ? 'shadow-xs' : 'shadow-none')}
    >
      <MetricContent {...content} />
      {detail && <dd data-slot='metric-detail' className='text-xs text-muted-foreground wrap-anywhere'>{detail}</dd>}
      {footer && <dd className='mt-auto'><MetricFooter rows={footer} /></dd>}
    </Card>
  )
}

type MetricRows = ReadonlyArray<readonly [label: string, value: ReactNode]>

export function MetricFooter({ rows, slot = 'metric-footer' }: { rows: MetricRows; slot?: string }) {
  return (
    <dl data-slot={slot} className='flex flex-col gap-1 border-t pt-2 text-[11px] sm:flex-row sm:flex-wrap sm:items-baseline sm:justify-between sm:gap-x-2 sm:text-xs'>
      {rows.map(([label, value]) => (
        <div key={label} className='flex min-w-0 flex-wrap items-baseline justify-between gap-x-1.5 only:grow'>
          <dt className='min-w-0 text-muted-foreground wrap-anywhere'>{label}</dt>
          <dd className='min-w-0 font-mono font-semibold text-foreground wrap-anywhere tabular-nums'>{value}</dd>
        </div>
      ))}
    </dl>
  )
}

export function MetricContent({ label, value, icon, iconClassName, testId }: MetricContentProps) {
  return (
    <>
      <dt className='flex min-w-0 items-center gap-2 text-sm text-muted-foreground wrap-anywhere'>
        {icon && (
          <span
            aria-hidden='true'
            className={cn('grid size-7 shrink-0 place-items-center rounded-md bg-muted text-foreground [&>svg]:size-4', iconClassName)}
          >
            {icon}
          </span>
        )}
        <span className='min-w-0'>{label}</span>
      </dt>
      <dd data-testid={testId} className='min-w-0 text-lg font-semibold wrap-anywhere tabular-nums sm:text-2xl'>{value}</dd>
    </>
  )
}
