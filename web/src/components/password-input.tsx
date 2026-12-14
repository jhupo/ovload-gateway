import * as React from 'react'
import { Eye, EyeOff } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { Button } from './ui/button'
import { Input } from './ui/input'

type PasswordInputProps = Omit<
  React.InputHTMLAttributes<HTMLInputElement>,
  'type'
> & {
  inputClassName?: string
  ref?: React.Ref<HTMLInputElement>
}

export function PasswordInput({
  className,
  disabled,
  inputClassName,
  ref,
  ...props
}: PasswordInputProps) {
  const [showPassword, setShowPassword] = React.useState(false)
  const { t } = useTranslation()

  return (
    <div className={cn('relative rounded-md', className)}>
      <Input
        type={showPassword ? 'text' : 'password'}
        className={cn('ps-3 pe-11 sm:text-sm', inputClassName)}
        ref={ref}
        disabled={disabled}
        {...props}
      />
      <Button
        type='button'
        size='icon'
        variant='ghost'
        disabled={disabled}
        className='absolute inset-e-0 top-1/2 size-11 -translate-y-1/2 touch-manipulation rounded-md text-muted-foreground hover:bg-transparent hover:text-foreground'
        onClick={() => setShowPassword((prev) => !prev)}
      >
        {showPassword ? <EyeOff aria-hidden='true' /> : <Eye aria-hidden='true' />}
        <span className='sr-only'>
          {showPassword ? t('common.hide_password') : t('common.show_password')}
        </span>
      </Button>
    </div>
  )
}
