'use client'

import { useState, type ComponentProps } from 'react'
import * as SwitchPrimitive from '@radix-ui/react-switch'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'

interface SwitchLabeledProps extends Omit<
  ComponentProps<typeof SwitchPrimitive.Root>,
  'onChange'
> {
  size?: 'default' | 'sm'
  containedMotion?: boolean
  onLabel?: string
  offLabel?: string
}

const SwitchLabeled = ({
  size = 'sm',
  containedMotion = false,
  checked: checkedProp,
  defaultChecked = false,
  onCheckedChange,
  onLabel,
  offLabel,
  className,
  ...props
}: SwitchLabeledProps) => {
  const { t } = useTranslation()
  onLabel ??= t('common.switchOn')
  offLabel ??= t('common.switchOff')
  const [uncontrolled, setUncontrolled] = useState(defaultChecked)
  const checked = checkedProp ?? uncontrolled
  const longestLabel = Math.max(onLabel.length, offLabel.length)
  // Hide the outgoing label immediately and reveal the new one behind the thumb.
  const revealLabel =
    'motion-safe:transition-opacity motion-safe:delay-75 motion-safe:duration-75'

  const updateChecked = (next: boolean) => {
    if (checkedProp === undefined) setUncontrolled(next)
    onCheckedChange?.(next)
  }

  return (
    // Radix renders a sibling form input; keep it inside the switch's bounds.
    <span className='relative inline-flex shrink-0'>
      <SwitchPrimitive.Root
        {...props}
        checked={checked}
        onCheckedChange={updateChecked}
        style={{
          ...props.style,
          width: `calc(${longestLabel}rem + ${size === 'sm' ? 2 : 2.75}rem)`,
        }}
        className={cn(
          'relative flex h-8 shrink-0 items-center rounded-full border border-transparent p-1 transition-colors outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50',
          size === 'sm' && 'h-6',
          containedMotion && 'overflow-hidden',
          checked ? 'bg-primary' : 'bg-input dark:bg-input/80',
          className
        )}
      >
        <span
          className={cn(
            'absolute start-2 text-xs font-medium tracking-wide text-primary-foreground uppercase',
            checked ? revealLabel : 'opacity-0'
          )}
          aria-hidden={!checked}
        >
          {onLabel}
        </span>
        <span
          className={cn(
            'absolute end-2 text-xs font-medium tracking-wide text-foreground uppercase',
            checked ? 'opacity-0' : revealLabel
          )}
          aria-hidden={checked}
        >
          {offLabel}
        </span>
        <SwitchPrimitive.Thumb
          className={cn(
            'pointer-events-none absolute start-1 z-10 flex shrink-0 items-center justify-center rounded-full bg-background shadow-sm motion-safe:transition-[inset-inline-start] motion-safe:duration-150 motion-safe:ease-in-out',
            size === 'sm'
              ? 'size-4 data-[state=checked]:start-[calc(100%-1.25rem)]'
              : 'size-6 data-[state=checked]:start-[calc(100%-1.75rem)]',
            checked ? 'dark:bg-primary-foreground' : 'dark:bg-foreground'
          )}
        >
          <span className='flex items-center gap-px'>
            {[0, 1, 2].map((i) => (
              <span
                key={i}
                className={cn(
                  'h-2.5 w-px rounded-full transition-colors',
                  size === 'sm' && 'h-2',
                  checked
                    ? 'bg-primary'
                    : 'bg-muted-foreground/50 dark:bg-background/50'
                )}
              />
            ))}
          </span>
        </SwitchPrimitive.Thumb>
      </SwitchPrimitive.Root>
    </span>
  )
}

export { SwitchLabeled }
