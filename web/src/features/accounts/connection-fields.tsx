import { useTranslation } from 'react-i18next'
import { type AccountUpstreamProtocol } from '@/api/upstream-accounts'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { PasswordInput } from '@/components/password-input'

export function AccountConnectionFields({
  baseUrl,
  apiKey,
  onBaseUrlChange,
  onApiKeyChange,
  invalid,
  validationId,
  replacement = false,
  upstreamProtocol,
}: {
  baseUrl: string
  apiKey: string
  onBaseUrlChange: (value: string) => void
  onApiKeyChange: (value: string) => void
  invalid: string | null
  validationId: string
  replacement?: boolean
  upstreamProtocol?: {
    value: AccountUpstreamProtocol
    onChange: (value: AccountUpstreamProtocol) => void
  }
}) {
  const { t } = useTranslation()
  return (
    <>
      <div className='space-y-2'>
        <Label htmlFor='account-baseUrl'>{t('upstreamAccounts.baseUrl')}</Label>
        <Input
          id='account-baseUrl'
          type='url'
          maxLength={2048}
          autoComplete='off'
          spellCheck={false}
          value={baseUrl}
          aria-invalid={invalid === 'baseUrl'}
          aria-describedby={invalid === 'baseUrl' ? validationId : undefined}
          onChange={(e) => onBaseUrlChange(e.target.value)}
        />
      </div>
      <div className='space-y-2'>
        <Label htmlFor='account-apiKey'>
          {replacement ? t('upstreamAccounts.replacementKey') : 'API Key'}
        </Label>
        <PasswordInput
          id='account-apiKey'
          maxLength={16384}
          autoComplete='new-password'
          spellCheck={false}
          value={apiKey}
          placeholder={replacement ? t('upstreamAccounts.keepKey') : undefined}
          aria-invalid={invalid === 'apiKey'}
          aria-describedby={invalid === 'apiKey' ? validationId : undefined}
          onChange={(e) => onApiKeyChange(e.target.value)}
        />
      </div>
      {upstreamProtocol && (
        <div className='space-y-2'>
          <Label htmlFor='account-upstream-protocol'>
            {t('relayProtocol.label')}
          </Label>
          <Select
            value={upstreamProtocol.value}
            onValueChange={(value) => {
              if (value === 'responses' || value === 'chat_completions')
                upstreamProtocol.onChange(value)
            }}
          >
            <SelectTrigger id='account-upstream-protocol' className='w-full'>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value='responses'>
                {t('relayProtocol.responses')}
              </SelectItem>
              <SelectItem value='chat_completions'>
                {t('relayProtocol.chatCompletions')}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>
      )}
    </>
  )
}
