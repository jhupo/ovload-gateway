import type { ReactNode } from 'react'

export function RecordSummary({
  title,
  description,
  status,
  action,
}: {
  title: ReactNode
  description?: ReactNode
  status?: ReactNode
  action?: ReactNode
}) {
  return (
    <div className='flex min-w-0 items-start gap-3'>
      <div className='min-w-0 flex-1 space-y-1'>
        <p className='text-sm font-medium wrap-anywhere'>{title}</p>
        {description && (
          <div className='text-xs wrap-anywhere text-muted-foreground tabular-nums'>
            {description}
          </div>
        )}
        {status}
      </div>
      {action}
    </div>
  )
}

export function RecordFields({
  fields,
}: {
  fields: ReadonlyArray<readonly [string, ReactNode]>
}) {
  return (
    <dl className='mt-3 space-y-2 border-t pt-3 text-xs'>
      {fields.map(([label, value]) => (
        <div key={label} className='flex flex-wrap justify-between gap-x-3 gap-y-1'>
          <dt className='text-muted-foreground'>{label}</dt>
          <dd className='min-w-0 wrap-anywhere tabular-nums'>{value}</dd>
        </div>
      ))}
    </dl>
  )
}
