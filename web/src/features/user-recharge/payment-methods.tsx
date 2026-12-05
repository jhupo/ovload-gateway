import type { RechargeMethod } from '@/api/payments'
import { CreditCard } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Label } from '@/components/ui/label'
import { RadioGroup, RadioGroupItem } from '@/components/ui/radio-group'

export function PaymentMethods({ methods, selected, onSelect, disabled }: { methods: RechargeMethod[]; selected?: RechargeMethod; onSelect: (method: RechargeMethod) => void; disabled: boolean }) {
  const { t } = useTranslation()
  if (!methods.length) return null
  return (
    <fieldset className='min-w-0 space-y-3' disabled={disabled}>
      <legend className='text-sm font-medium'>
        {t('userRecharge.method')}
      </legend>
      <RadioGroup
        disabled={disabled}
        aria-label={t('userRecharge.method')}
        value={selected ?? ''}
        onValueChange={value => { const method = methods.find(item => item === value); if (method) onSelect(method) }}
        className='grid grid-cols-2 gap-3'
      >
        {methods.map((method) => {
          return (
            <Label
              key={method}
              className='flex min-h-14 min-w-0 items-center gap-2 rounded-md border p-3'
            >
              <CreditCard
                className='size-4 shrink-0 text-muted-foreground'
                aria-hidden='true'
              />
              <span className='min-w-0 flex-1 text-sm break-words'>
                {t(`userRecharge.${method}`)}
              </span>
              <RadioGroupItem
                disabled={disabled}
                value={method}
                aria-label={t(`userRecharge.${method}`)}
              />
            </Label>
          )
        })}
      </RadioGroup>
    </fieldset>
  )
}
