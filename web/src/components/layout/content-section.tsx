import { type ReactNode } from 'react'
import { Separator } from '@/components/ui/separator'

export function ContentSection({
  title,
  children,
  fill = false,
}: {
  title: string
  children: ReactNode
  fill?: boolean
}) {
  return (
    <div data-card-effect='reveal' className='flex min-h-0 flex-1 flex-col'>
      <div className='flex-none'>
        <h3 className='text-lg font-medium'>{title}</h3>
      </div>
      <Separator className='my-4 flex-none' />
      {fill ? (
        <div className='@container/profile flex min-h-0 flex-1 flex-col overflow-hidden'>
          {children}
        </div>
      ) : (
        <div
          className='faded-bottom h-full w-full overflow-y-auto scroll-smooth pe-4 pb-12 motion-reduce:scroll-auto'
        >
          <div
            className='@container/profile relative -mx-1 px-1.5'
          >
            {children}
          </div>
        </div>
      )}
    </div>
  )
}
