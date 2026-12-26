'use client'

import {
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
import { TabsUnderlineList } from './tabs-05'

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
  const content = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    content.current?.scrollTo({ top: 0, left: 0, behavior: 'instant' })
  }, [value])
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
          'shrink-0 md:w-48 md:self-stretch md:border-e md:border-border md:pe-4',
          navigationClassName
        )}
      >
        {mobile ? (
          <TabsUnderlineList value={value} label={label} items={items} />
        ) : (
          <LayoutGroup id={id}>
            <TabsList
              aria-label={label}
              className='hidden h-auto w-full flex-col justify-start gap-1.5 rounded-none bg-transparent p-0 md:flex'
            >
              {items.map((tab) => {
                const Icon = tab.icon
                const active = value === tab.id
                return (
                  <TabsTrigger
                    key={tab.id}
                    value={tab.id}
                    disabled={tab.disabled}
                    className='relative min-h-10 w-full flex-none cursor-pointer justify-start gap-3 rounded-lg border-0 bg-transparent px-4 py-2 text-sm font-medium whitespace-nowrap text-muted-foreground shadow-none transition-[color,transform] duration-100 after:hidden hover:bg-muted/50 hover:text-foreground active:scale-[0.98] data-[state=active]:border-transparent data-[state=active]:bg-transparent data-[state=active]:text-primary data-[state=active]:shadow-none motion-reduce:active:scale-100 dark:data-[state=active]:border-transparent dark:data-[state=active]:bg-transparent'
                  >
                    <Icon aria-hidden='true' className='relative z-10 size-4' />
                    <span className='relative z-10'>{tab.label}</span>
                    {active && (
                      <motion.div
                        data-slot='tabs-active-background'
                        layoutId={id + '-bg'}
                        className='pointer-events-none absolute inset-0 z-0 rounded-lg bg-primary/10 dark:bg-primary/12'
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
                        className='pointer-events-none absolute start-0 top-1/4 bottom-1/4 z-10 w-1 rounded-e-full bg-primary'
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
        )}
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
