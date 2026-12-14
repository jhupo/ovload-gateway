import { MetricList } from '@/components/data-table/metric-list'

export function MetricRows({
  entries,
  className,
}: {
  entries: [label: string, value: string, tone?: string][]
  className?: string
}) {
  return (
    <MetricList className={className}>
      {entries.map(([label, value, tone = '']) => (
        <div key={label} className='contents'>
          <dt className='opacity-70'>{label}</dt>
          <dd className={`text-left font-medium whitespace-nowrap ${tone}`}>
            {value}
          </dd>
        </div>
      ))}
    </MetricList>
  )
}
