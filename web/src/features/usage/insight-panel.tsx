import type { ReactNode } from 'react'
import { motion, useReducedMotion } from 'motion/react'
import { Card } from '@/components/ui/card'

export function MetricStrip({
  items,
  cols = 4,
  stripKey,
}: {
  items: { label: string; value: string; tone?: string }[]
  cols?: 3 | 4
  stripKey?: string
}) {
  const reducedMotion = useReducedMotion()
  return (
    <motion.div
      key={stripKey}
      initial={reducedMotion ? false : { opacity: 0, y: 4 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
      className={`grid gap-2 rounded-xl bg-muted/45 px-2 py-2 ${
        cols === 3 ? 'grid-cols-3' : 'grid-cols-2 sm:grid-cols-4'
      }`}
    >
      {items.map((item) => (
        <div key={item.label} className='grid min-w-0 gap-0.5 px-1.5'>
          <span
            className='text-[11px] wrap-anywhere font-semibold text-muted-foreground'
            title={item.label}
          >
            {item.label}
          </span>
          <strong
            className={`truncate font-mono text-sm font-bold tabular-nums ${
              item.tone ?? 'text-foreground'
            }`}
            title={item.value}
          >
            {item.value}
          </strong>
        </div>
      ))}
    </motion.div>
  )
}

export function InsightPanel({ title, description, actions, children }: {
  title: string
  description?: string
  actions?: ReactNode
  children: ReactNode
}) {
  return (
    <Card effect='reveal' className='min-h-[340px] min-w-0 gap-3 overflow-hidden p-4 xl:min-h-[360px]'>
      <div className='flex flex-wrap items-start justify-between gap-2'>
        <div className='min-w-0'>
          <h2 className='text-sm font-semibold wrap-anywhere'>{title}</h2>
          {description && <p className='text-xs text-muted-foreground wrap-anywhere'>{description}</p>}
        </div>
        {actions}
      </div>
      {children}
    </Card>
  )
}
