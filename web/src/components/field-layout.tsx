import { type ComponentProps, type ReactNode } from 'react'
import { Label } from '@/components/ui/label'
import { cn } from '@/lib/utils'

export function FieldError(props: ComponentProps<'span'>) {
  return <span hidden {...props} />
}

export function fieldControlProps(
  id: string,
  error?: ReactNode,
  description?: ReactNode
) {
  return {
    id,
    'aria-invalid': !!error,
    'aria-describedby':
      [description && `${id}-help`, error && `${id}-error`].filter(Boolean).join(' ') || undefined,
  }
}

export function FieldLayout({
  id,
  label,
  labelAction,
  error,
  description,
  className,
  children,
}: {
  id: string
  label: ReactNode
  labelAction?: ReactNode
  error?: ReactNode
  description?: ReactNode
  className?: string
  children: ReactNode
}) {
  const fieldLabel = <Label htmlFor={id}>{label}</Label>
  return (
    <div className={cn('min-w-0 space-y-2', className)}>
      {error && <FieldError id={`${id}-error`}>{error}</FieldError>}
      {labelAction ? (
        <div className='flex flex-wrap items-center justify-between gap-x-2'>
          {fieldLabel}
          {labelAction}
        </div>
      ) : fieldLabel}
      {children}
      {description && (
        <p id={`${id}-help`} data-slot='field-description' className='text-xs text-muted-foreground'>
          {description}
        </p>
      )}
    </div>
  )
}
