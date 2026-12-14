import { useLayoutEffect, useRef, type ReactElement, type ReactNode } from 'react'
import { Slot } from '@radix-ui/react-slot'
import { type LucideIcon } from 'lucide-react'
import { motion, useReducedMotion, useSpring } from 'motion/react'
import { Tabs as TabsPrimitive } from 'radix-ui'
import { cn } from '@/lib/utils'

type TabItem = { id: string; label: string; icon?: LucideIcon; disabled?: boolean }

type TabsUnderlineProps<Item extends TabItem> = {
  value?: string
  label: string
  items: readonly Item[]
  className?: string
}

const triggerClassName =
  'group/underline-tab relative isolate inline-flex min-h-11 shrink-0 cursor-pointer items-center justify-center px-3 text-sm font-medium whitespace-nowrap text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring disabled:pointer-events-none disabled:opacity-50 data-[selected=true]:text-foreground motion-reduce:transition-none'

function UnderlineTabLabel({ item }: { item: TabItem }) {
  const Icon = item.icon

  return (
    <span className='relative isolate flex items-center gap-2'>
      <span aria-hidden='true' className='pointer-events-none absolute -inset-x-2 -inset-y-1.5 -z-10 rounded-md bg-muted/70 opacity-0 transition-opacity group-hover/underline-tab:opacity-100 motion-reduce:transition-none' />
      {Icon && <Icon aria-hidden='true' className='size-4 shrink-0' />}
      {item.label}
    </span>
  )
}

const indicatorSpring = { stiffness: 400, damping: 30 }

function UnderlineRail({ value, className, children }: { value?: string; className?: string; children: ReactNode }) {
  const rail = useRef<HTMLDivElement>(null)
  const track = useRef<HTMLDivElement>(null)
  const underline = useRef<HTMLSpanElement>(null)
  const visible = useRef(false)
  const reduceMotion = useReducedMotion()
  const x = useSpring(0, indicatorSpring)
  const width = useSpring(0, indicatorSpring)

  useLayoutEffect(() => {
    const container = rail.current
    const content = track.current
    const indicator = underline.current
    if (!container || !content || !indicator) return
    const selected = content.querySelector('[data-selected=true]')
    if (!selected) {
      indicator.hidden = true
      visible.current = false
      return
    }

    // Measure in the rail's own coordinates so a sticky ancestor cannot move the underline.
    const position = (animate: boolean) => {
      const bounds = selected.getBoundingClientRect()
      const left = bounds.left - content.getBoundingClientRect().left
      if (animate && visible.current && !reduceMotion) {
        x.set(left)
        width.set(bounds.width)
      } else {
        x.jump(left)
        width.jump(bounds.width)
      }
      indicator.hidden = false
      visible.current = true
    }

    position(true)
    const railBounds = container.getBoundingClientRect()
    const selectedBounds = selected.getBoundingClientRect()
    if (selectedBounds.left < railBounds.left) {
      container.scrollLeft += selectedBounds.left - railBounds.left
    } else if (selectedBounds.right > railBounds.right) {
      container.scrollLeft += selectedBounds.right - railBounds.right
    }

    let initialResize = true
    const observer = new ResizeObserver(() => {
      // The observer always delivers an initial notification, including after a tab change.
      if (initialResize) initialResize = false
      else position(false)
    })
    for (const tab of content.querySelectorAll('[data-selected]')) observer.observe(tab)
    return () => observer.disconnect()
  }, [value, reduceMotion, width, x])

  return (
    <div
      ref={rail}
      data-slot='tabs-05-rail'
      className={cn('min-w-0 overflow-x-auto overscroll-x-contain border-b border-border [scrollbar-width:none]', className)}
    >
      <div ref={track} className='relative w-max min-w-full'>
        {children}
        <motion.span
          ref={underline}
          style={{ x, width }}
          hidden
          aria-hidden='true'
          data-slot='tabs-05-indicator'
          className='pointer-events-none absolute bottom-0 left-0 h-0.5 rounded-t bg-primary'
        />
      </div>
    </div>
  )
}

export function TabsUnderlineNav<Item extends TabItem>({ value, label, items, className, renderLink }: TabsUnderlineProps<Item> & {
  renderLink: (item: Item, children: ReactNode, selected: boolean) => ReactElement
}) {
  return (
    <UnderlineRail value={value} className={className}>
      <nav aria-label={label} className='flex w-max min-w-full items-center'>
        {items.map((item) => {
          const selected = value === item.id
          return (
            <Slot key={item.id} className={triggerClassName} data-selected={selected}>
              {renderLink(item, <UnderlineTabLabel item={item} />, selected)}
            </Slot>
          )
        })}
      </nav>
    </UnderlineRail>
  )
}

export function TabsUnderlineList({ value, label, items, className }: TabsUnderlineProps<TabItem>) {
  return (
    <UnderlineRail value={value} className={className}>
      <TabsPrimitive.List aria-label={label} className='flex w-max min-w-full items-center'>
        {items.map((item) => {
          const selected = value === item.id
          return (
            <TabsPrimitive.Trigger
              key={item.id}
              value={item.id}
              disabled={item.disabled}
              data-selected={selected}
              className={triggerClassName}
            >
              <UnderlineTabLabel item={item} />
            </TabsPrimitive.Trigger>
          )
        })}
      </TabsPrimitive.List>
    </UnderlineRail>
  )
}
