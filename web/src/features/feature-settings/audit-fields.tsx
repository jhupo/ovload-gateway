import { useId, type ChangeEvent } from 'react'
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
import { SettingsControlCard } from '@/components/settings-control-card'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { type AuditErrors } from './audit-draft'

export function Field({
  path,
  label,
  value,
  onChange,
  errors,
  min,
  max,
  step,
  placeholder,
  multiline = false,
  disabled = false,
  maxLength,
}: {
  path: string
  label: string
  value: string
  onChange?: (value: string) => void
  errors?: AuditErrors
  min?: number
  max?: number
  step?: string
  placeholder?: string
  multiline?: boolean
  maxLength?: number
  disabled?: boolean
}) {
  const { t } = useTranslation()
  const id = useId()
  const code = errors?.[path]
  const error = code && t('auditSettings.' + code)
  const props = {
    ...fieldControlProps(id, error),
    value,
    disabled,
    placeholder,
    name: path,
    'data-audit-field': path,
    onChange: (event: ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) =>
      onChange?.(event.target.value),
  }
  return (
    <FieldLayout id={id} label={label} error={error}>
      {multiline ? (
        <Textarea
          {...props}
          maxLength={maxLength ?? 20000}
          className='min-h-24 resize-y'
        />
      ) : (
        <Input
          {...props}
          type={min !== undefined ? 'number' : 'text'}
          inputMode={min !== undefined ? 'decimal' : undefined}
          min={min}
          max={max}
          step={step ?? '1'}
          maxLength={
            maxLength ??
            (path.endsWith('blockMessage')
              ? 1000
              : path.endsWith('model')
                ? 160
                : path === 'name'
                  ? 80
                  : 2048)
          }
          spellCheck={false}
          autoComplete='off'
        />
      )}
    </FieldLayout>
  )
}
export function Choice({
  path,
  label,
  value,
  options,
  onChange,
  errors,
}: {
  path: string
  label: string
  value: string
  options: { value: string; label: string }[]
  onChange: (value: string) => void
  errors?: AuditErrors
}) {
  const id = useId()
  const { t } = useTranslation()
  const code = errors?.[path]
  const error = code && t('auditSettings.' + code)
  return (
    <FieldLayout id={id} label={label} error={error}>
      <Select value={value} onValueChange={onChange}>
        <SelectTrigger
          {...fieldControlProps(id, error)}
          className='w-full'
          data-audit-field={path}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {options.map((option) => (
            <SelectItem key={option.value} value={option.value}>
              {option.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </FieldLayout>
  )
}
export function Toggle({
  label,
  checked,
  onChange,
  disabled = false,
}: {
  label: string
  checked: boolean
  onChange: (value: boolean) => void
  disabled?: boolean
}) {
  return (
    <SettingsControlCard title={label} compact>
      <SwitchLabeled
        size='sm'
        containedMotion
        aria-label={label}
        checked={checked}
        disabled={disabled}
        onCheckedChange={onChange}
      />
    </SettingsControlCard>
  )
}
