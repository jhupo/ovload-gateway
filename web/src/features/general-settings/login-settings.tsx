import { useRef } from 'react'
import { X } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { Separator } from '@/components/ui/separator'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { ConfigurationSection } from '@/components/configuration-section'
import { SettingsControlCard } from '@/components/settings-control-card'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { appendEmailWhitelist, emailWhitelistTags, type LoginSettings } from './login'

function CapabilitySwitch({
  available,
  reason,
  ...props
}: React.ComponentProps<typeof SwitchLabeled> & {
  available: boolean
  reason: string
}) {
  if (available || props.checked) return <SwitchLabeled {...props} />
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span className='inline-flex' tabIndex={0} aria-label={reason}>
          <SwitchLabeled {...props} disabled />
        </span>
      </TooltipTrigger>
      <TooltipContent>{reason}</TooltipContent>
    </Tooltip>
  )
}

export function RegistrationSettings({
  value,
  onChange,
  whitelistInput,
  onWhitelistInputChange,
  errors,
  mailAvailable,
}: {
  value: LoginSettings
  onChange: (value: LoginSettings) => void
  whitelistInput: string
  onWhitelistInputChange: (value: string) => void
  errors: Record<string, string>
  mailAvailable: boolean
}) {
  const { t } = useTranslation()
  const input = useRef<HTMLInputElement>(null)
  const tags = emailWhitelistTags(value.emailWhitelist)
  const updateTags = (next: string[]) =>
    onChange({ ...value, emailWhitelist: next.join('\n') })
  const commit = (text: string) => {
    const emailWhitelist = appendEmailWhitelist(value.emailWhitelist, text)
    if (emailWhitelist !== value.emailWhitelist)
      onChange({ ...value, emailWhitelist })
    onWhitelistInputChange('')
  }
  const labelKey = (
    key: 'openRegistration' | 'emailVerification' | 'passwordRecoveryEnabled'
  ) => (key === 'passwordRecoveryEnabled' ? 'passwordRecovery' : key)
  return (
    <ConfigurationSection title={t('generalSettings.registrationLogin')}>
      <div className='grid gap-3 @xl/settings:grid-cols-2 @3xl/settings:grid-cols-3'>
        {(
          [
            'openRegistration',
            'emailVerification',
            'passwordRecoveryEnabled',
          ] as const
        ).map((key) => (
          <SettingsControlCard
            key={key}
            compact
            title={t('generalSettings.' + labelKey(key))}
          >
            <CapabilitySwitch
              available={key === 'openRegistration' || mailAvailable}
              reason={t('generalSettings.mailRequired')}
              size='sm'
              containedMotion
              aria-label={t('generalSettings.' + labelKey(key))}
              checked={value[key]}
              onCheckedChange={(checked) =>
                onChange({ ...value, [key]: checked })
              }
            />
          </SettingsControlCard>
        ))}
      </div>
      <Separator />
      <div
        className={cn(
          'flex min-h-9 w-full flex-wrap items-center gap-1.5 rounded-md border border-input bg-transparent px-2.5 py-1.5 text-sm shadow-xs transition-[color,box-shadow] focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/50 dark:bg-input/30',
          errors.emailWhitelist &&
            'border-destructive focus-within:border-destructive focus-within:ring-destructive/20'
        )}
        onClick={() => input.current?.focus()}
      >
        {tags.map((tag) => (
          <span
            key={tag}
            className='inline-flex min-w-0 max-w-full items-center gap-1 rounded bg-muted px-2 py-0.5 text-xs font-medium text-foreground'
          >
            <span className='break-all'>{tag}</span>
            <button
              type='button'
              aria-label={t('settingsSelection.remove', { name: tag })}
              className='shrink-0 rounded-sm p-0.5 hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50'
              onClick={() => updateTags(tags.filter((entry) => entry !== tag))}
            >
              <X aria-hidden='true' className='size-3' />
            </button>
          </span>
        ))}
        <input
          ref={input}
          id='registration-email-whitelist'
          name='emailWhitelist'
          autoComplete='off'
          spellCheck={false}
          value={whitelistInput}
          aria-label={t('generalSettings.emailWhitelist')}
          placeholder={t('generalSettings.emailWhitelistPlaceholder')}
          aria-invalid={!!errors.emailWhitelist}
          aria-describedby={
            errors.emailWhitelist
              ? 'registration-email-whitelist-error'
              : undefined
          }
          className='min-w-32 flex-1 scroll-mt-24 scroll-mb-24 bg-transparent text-sm outline-none placeholder:text-muted-foreground disabled:opacity-50'
          onChange={(event) => onWhitelistInputChange(event.target.value)}
          onBlur={(event) => {
            if (event.currentTarget.value) commit(event.currentTarget.value)
          }}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing) return
            if (['Enter', ',', '\uFF0C'].includes(event.key)) {
              event.preventDefault()
              commit(event.currentTarget.value)
            } else if (
              event.key === 'Backspace' && !event.currentTarget.value && tags.length
            ) {
              event.preventDefault()
              updateTags(tags.slice(0, -1))
            }
          }}
          onPaste={(event) => {
            const text = event.clipboardData.getData('text')
            if (!/[,\uFF0C\s]/.test(text)) return
            event.preventDefault()
            const { value: current, selectionStart, selectionEnd } =
              event.currentTarget
            commit(
              current.slice(0, selectionStart ?? 0) +
                text +
                current.slice(selectionEnd ?? current.length)
            )
          }}
        />
        {errors.emailWhitelist && (
          <p id='registration-email-whitelist-error' className='sr-only'>
            {errors.emailWhitelist}
          </p>
        )}
      </div>
    </ConfigurationSection>
  )
}
