import { useId } from 'react'
import { useTranslation } from 'react-i18next'
import { Input } from '@/components/ui/input'
import { FieldLayout, fieldControlProps } from '@/components/field-layout'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'

export function PaymentField({
  name,
  label,
  value,
  onChange,
  error,
  numeric,
  maxLength = 500,
  multiline = false,
  placeholder,
}: {
  name: string
  label?: string
  value: string
  onChange: (value: string) => void
  error?: string
  numeric?: boolean
  maxLength?: number
  multiline?: boolean
  placeholder?: string
}) {
  const { t } = useTranslation()
  const id = useId()
  const text = label ?? t('paymentSettings.' + name)
  const message = error && t('paymentSettings.' + error, { field: text })
  const props = {
    ...fieldControlProps(id, message),
    name,
    value,
    placeholder,
    maxLength,
    autoComplete: 'off',
    spellCheck: false,
    onChange: (
      event: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>
    ) => onChange(event.target.value),
  }
  return (
    <FieldLayout id={id} label={text} error={message}>
      {multiline ? (
        <Textarea {...props} rows={4} />
      ) : (
        <Input {...props} inputMode={numeric ? 'decimal' : undefined} />
      )}
    </FieldLayout>
  )
}
export function PaymentSelect({
  name,
  value,
  options,
  onChange,
}: {
  name: string
  value: string
  options: readonly string[]
  onChange: (value: string) => void
}) {
  const { t } = useTranslation()
  const id = useId()
  return (
    <FieldLayout id={id} label={t('paymentSettings.' + name)}>
      <Select value={value} onValueChange={onChange}>
        <SelectTrigger
          id={id}
          className='w-full'
          aria-label={t('paymentSettings.' + name)}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {options.map((option) => (
            <SelectItem key={option} value={option}>
              {t('paymentSettings.options.' + option, { defaultValue: option })}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </FieldLayout>
  )
}
export function PaymentToggle({
  name,
  value,
  onChange,
  disabled = false,
}: {
  name: string
  value: boolean
  onChange: (value: boolean) => void
  disabled?: boolean
}) {
  const { t } = useTranslation()
  return (
    <div className='flex min-h-9 items-center justify-between gap-4'>
      <span className='text-sm font-medium'>
        {t('paymentSettings.' + name)}
      </span>
      <SwitchLabeled
        size='sm'
        containedMotion
        checked={value}
        disabled={disabled}
        onCheckedChange={onChange}
        aria-label={t('paymentSettings.' + name)}
      />
    </div>
  )
}
