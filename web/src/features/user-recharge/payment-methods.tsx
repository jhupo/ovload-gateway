import { MessagesSquare } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { RechargeMethod } from '@/api/payments'
import { Label } from '@/components/ui/label'
import { RadioGroup, RadioGroupItem } from '@/components/ui/radio-group'

export function PaymentMethodIcon({ method }: { method: RechargeMethod }) {
  return method === 'wechat' ? (
    <MessagesSquare
      className='size-6 shrink-0 rounded-md bg-[#07b963] p-1 text-white'
      aria-hidden
    />
  ) : (
    <span
      className='grid size-6 shrink-0 place-items-center rounded-md bg-[#1677ff] text-base font-semibold text-white'
      aria-hidden
    >
      支
    </span>
  )
}

export function PaymentMethods({
  methods,
  selected,
  onSelect,
  disabled,
}: {
  methods: RechargeMethod[]
  selected?: RechargeMethod
  onSelect: (method: RechargeMethod) => void
  disabled: boolean
}) {
  const { t } = useTranslation()
  if (!methods.length) return null
  return (
    <fieldset
      className='@container/methods min-w-0 space-y-3'
      disabled={disabled}
    >
      <legend className='font-semibold'>{t('userRecharge.method')}</legend>
      <RadioGroup
        disabled={disabled}
        aria-label={t('userRecharge.method')}
        value={selected ?? ''}
        onValueChange={(value) => {
          const method = methods.find((item) => item === value)
          if (method) onSelect(method)
        }}
        className='grid grid-cols-1 gap-2 sm:gap-3 @min-[17rem]/methods:grid-cols-2'
      >
        {methods.map((method) => {
          return (
            <Label
              key={method}
              className='flex min-h-13 min-w-0 cursor-pointer items-center gap-1.5 rounded-lg border px-2 py-2 transition-colors only:col-span-full hover:bg-muted/50 has-[[data-state=checked]]:border-foreground has-[[data-state=checked]]:bg-muted/40 has-[[data-state=checked]]:ring-1 has-[[data-state=checked]]:ring-foreground sm:min-h-14 sm:px-3'
            >
              <PaymentMethodIcon method={method} />
              <span className='min-w-0 flex-1 text-[13px] sm:text-sm'>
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
