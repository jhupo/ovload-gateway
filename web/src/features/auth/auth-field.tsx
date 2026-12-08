import { forwardRef, useId, useState, type InputHTMLAttributes } from 'react'
import { Eye, EyeOff, type LucideIcon } from 'lucide-react'
import { cn } from '@/lib/utils'

export type AuthFieldProps = InputHTMLAttributes<HTMLInputElement> & {
  label: string
  optionalLabel?: string
  icon: LucideIcon
  hint?: string
  error?: string
}

export const AuthField = forwardRef<HTMLInputElement, AuthFieldProps>(
  function AuthField(
    {
      label,
      optionalLabel,
      icon: Icon,
      hint,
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
    const isPassword = type === 'password'
    const [showPassword, setShowPassword] = useState(false)

    return (
      <div className='space-y-1.5'>
        <label
          htmlFor={inputId}
          className='flex items-center gap-1.5 text-xs font-medium text-foreground/90'
        >
          <span>{label}</span>
          {optionalLabel && (
            <span className='font-normal text-muted-foreground'>
              ({optionalLabel})
            </span>
          )}
        </label>
        <div className='relative'>
          <Icon
            className='pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground/75'
            aria-hidden='true'
          />
          <input
            ref={ref}
            id={inputId}
            type={isPassword && showPassword ? 'text' : type}
            aria-invalid={Boolean(error) || props['aria-invalid']}
            className={cn(
              'flex h-10 w-full rounded-lg border border-input bg-background/80 ps-9 text-sm text-foreground transition-colors outline-none placeholder:text-muted-foreground/65 focus-visible:border-blue-500 focus-visible:ring-2 focus-visible:ring-blue-500/20 disabled:cursor-not-allowed disabled:opacity-50',
              isPassword ? 'pe-10' : 'pe-3',
              error &&
                'border-destructive focus-visible:border-destructive focus-visible:ring-destructive/20',
              className
            )}
            {...props}
          />
          {isPassword && (
            <button
              type='button'
              tabIndex={-1}
              aria-label={showPassword ? 'Hide password' : 'Show password'}
              onClick={() => setShowPassword((prev) => !prev)}
              className='absolute end-2.5 top-1/2 inline-flex size-7 -translate-y-1/2 items-center justify-center rounded-md text-muted-foreground/75 transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring'
            >
              {showPassword ? (
                <EyeOff className='size-4' aria-hidden='true' />
              ) : (
                <Eye className='size-4' aria-hidden='true' />
              )}
            </button>
          )}
        </div>
        {error ? (
          <p role='alert' className='text-xs text-destructive'>
            {error}
          </p>
        ) : hint ? (
          <p className='text-[11px] text-muted-foreground'>{hint}</p>
        ) : null}
      </div>
    )
  }
)
