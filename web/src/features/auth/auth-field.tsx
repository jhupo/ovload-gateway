import { forwardRef, useId, type InputHTMLAttributes, type ReactNode } from 'react'
import { type LucideIcon } from 'lucide-react'
import { FieldLayout, fieldControlProps } from '@/components/field-layout'
import { PasswordInput } from '@/components/password-input'
import { Input } from '@/components/ui/input'
import { cn } from '@/lib/utils'

type AuthFieldProps = InputHTMLAttributes<HTMLInputElement> & {
  label: string
  labelAction?: ReactNode
  icon: LucideIcon
  hint?: string
  error?: string
}

export const AuthField = forwardRef<HTMLInputElement, AuthFieldProps>(
  function AuthField(
    {
      label,
      labelAction,
      icon: Icon,
      hint: description,
      error,
      type = 'text',
      className,
      id,
      ...props
    },
    ref
  ) {
    const generatedId = useId()
    const inputId = id ?? generatedId
    const accessibility = fieldControlProps(inputId, error, description)
    const describedBy = [props['aria-describedby'], accessibility['aria-describedby']].filter(Boolean).join(' ')
    const inputProps = {
      ...props,
      ref,
      id: accessibility.id,
      'aria-invalid': accessibility['aria-invalid'] || props['aria-invalid'],
      'aria-describedby': describedBy || undefined,
    }
    const inputClassName = cn('h-11 rounded-lg bg-background/80 ps-9 sm:text-sm dark:bg-background/80', className)

    return (
      <FieldLayout
        id={inputId}
        label={label}
        labelAction={labelAction ?? (description && (
          <span id={`${inputId}-help`} className='text-[11px] text-muted-foreground'>
            {description}
          </span>
        ))}
        error={error}
        description={labelAction ? description : undefined}
        className='space-y-1.5 [&_[data-slot=label]]:text-xs [&_[data-slot=label]]:text-foreground/90 [&>[data-slot=field-description]]:text-[11px]'
      >
        <div className='relative'>
          <Icon
            className='pointer-events-none absolute start-3 top-1/2 z-10 size-4 -translate-y-1/2 text-muted-foreground/75'
            aria-hidden='true'
          />
          {type === 'password' ? (
            <PasswordInput {...inputProps} inputClassName={inputClassName} />
          ) : (
            <Input {...inputProps} type={type} className={inputClassName} />
          )}
        </div>
      </FieldLayout>
    )
  }
)
