'use client'

import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  type ReactNode,
} from 'react'
import { type LucideIcon } from 'lucide-react'
import { LayoutGroup, motion, useReducedMotion } from 'motion/react'
import { cn } from '@/lib/utils'
import { useIsMobile } from '@/hooks/use-mobile'
import { Tabs, TabsList, TabsTrigger, TabsContent } from '@/components/ui/tabs'

type VerticalTabsProps = {
  value: string
  onValueChange: (value: string) => void
  label: string
  items: { id: string; label: string; icon: LucideIcon; disabled?: boolean }[]
  children: ReactNode
  fillContent?: boolean
  className?: string
  navigationClassName?: string
}

export default function TabsVertical({
  value,
  onValueChange,
  label,
  items,
  children,
  fillContent = false,
  className,
  navigationClassName,
}: VerticalTabsProps) {
  const id = useId()
  const mobile = useIsMobile()
  const reduced = useReducedMotion()
  const list = useRef<HTMLDivElement>(null)
  const content = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    content.current?.scrollTo({ top: 0, left: 0, behavior: 'instant' })
  }, [value])
  useEffect(() => {
    if (!mobile || !list.current) return
    const active = list.current.querySelector<HTMLElement>(
      '[data-state=active]'
    )
    if (!active) return
    const container = list.current.getBoundingClientRect()
    const tab = active.getBoundingClientRect()
    const offset =
      tab.left < container.left
        ? tab.left - container.left
        : tab.right > container.right
          ? tab.right - container.right
          : 0
    if (offset) list.current.scrollLeft += offset
  }, [value, mobile, items])
  return (
    <Tabs
      value={value}
      onValueChange={onValueChange}
      orientation={mobile ? 'horizontal' : 'vertical'}
      className={cn(
        'flex min-h-0 w-full min-w-0 flex-1 flex-col gap-6 overflow-hidden md:flex-row md:gap-8',
        className
      )}
    >
      <div
        className={cn(
          'shrink-0 md:w-48 md:self-stretch md:border-r md:border-border md:pr-4',
          navigationClassName
        )}
      >
        <LayoutGroup id={id}>
          <TabsList
            ref={list}
            aria-label={label}
            className='no-scrollbar inline-flex h-auto w-fit max-w-full shrink-0 justify-start gap-0.5 overflow-x-auto overflow-y-hidden rounded-xl border border-border/50 bg-muted/50 p-1 data-[orientation=horizontal]:h-auto md:flex md:w-full md:flex-col md:gap-1.5 md:overflow-visible md:rounded-none md:border-0 md:bg-transparent md:p-0'
          >
            {items.map((tab) => {
              const Icon = tab.icon
              const active = value === tab.id
              return (
                <TabsTrigger
                  key={tab.id}
                  value={tab.id}
                  disabled={tab.disabled}
                  className={cn(
                    'relative min-h-9 w-auto flex-none cursor-pointer justify-center gap-2 rounded-lg border-0 bg-transparent px-3.5 py-1.5 text-sm font-medium whitespace-nowrap text-muted-foreground shadow-none transition-[color,transform] duration-100 after:hidden hover:text-foreground active:scale-[0.98] motion-reduce:active:scale-100 data-[state=active]:border-transparent data-[state=active]:bg-transparent data-[state=active]:text-foreground data-[state=active]:shadow-none md:min-h-10 md:w-full md:justify-start md:gap-3 md:px-4 md:py-2 md:hover:bg-muted/50 md:data-[state=active]:text-primary dark:data-[state=active]:border-transparent dark:data-[state=active]:bg-transparent',
                    active && 'text-foreground md:text-primary'
                  )}
                >
                  <Icon aria-hidden='true' className='relative z-10 size-4' />
                  <span className='relative z-10'>{tab.label}</span>
                  {active && (
                    <motion.div
                      data-slot='tabs-active-background'
                      layoutId={id + '-bg'}
                      className='pointer-events-none absolute inset-0 z-0 rounded-lg bg-background shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-border/60 md:bg-primary/10 md:shadow-none md:ring-0 dark:bg-card md:dark:bg-primary/12'
                      initial={false}
                      transition={
                        reduced
                          ? { duration: 0 }
                          : { type: 'spring', bounce: 0, duration: 0.32 }
                      }
                    />
                  )}
                  {active && (
                    <motion.div
                      data-slot='tabs-active-indicator'
                      layoutId={id + '-indicator'}
                      className='pointer-events-none absolute top-1/4 bottom-1/4 left-0 z-10 hidden w-1 rounded-r-full bg-primary md:block'
                      initial={false}
                      transition={
                        reduced
                          ? { duration: 0 }
                          : { type: 'spring', bounce: 0, duration: 0.32 }
                      }
                    />
                  )}
                </TabsTrigger>
              )
            })}
          </TabsList>
        </LayoutGroup>
      </div>
      <div
        ref={content}
        data-slot='settings-content'
        className={cn(
          'min-h-0 min-w-0 flex-1 overscroll-contain md:pe-2',
          fillContent
            ? 'flex flex-col overflow-hidden'
            : 'overflow-y-auto pb-24 [scrollbar-gutter:stable] md:pb-6'
        )}
      >
        {items.map((tab) => (
          <TabsContent
            key={tab.id}
            value={tab.id}
            className={cn(
              'm-0 outline-none',
              fillContent && 'min-h-0 flex-1 flex-col data-[state=active]:flex'
            )}
          >
            {value === tab.id ? children : null}
          </TabsContent>
        ))}
      </div>
    </Tabs>
  )
}
