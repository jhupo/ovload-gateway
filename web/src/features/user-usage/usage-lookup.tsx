import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { getCustomerUsage } from '@/api/customer-usage'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { useUsageFormat } from './format'
import { MetricRows } from './metric-preview'
import { outputRate } from './record-facts'

export function UsageLookup({
  id,
  owner,
  openRequest,
}: {
  id?: string
  owner?: string
  openRequest: (id?: string) => void
}) {
  const [input, setInput] = useState('')
  const { t } = useTranslation()
  const tr = (key: string) => t(`liveUsage.${key}`)
  const format = useUsageFormat()
  const detail = useQuery({
    queryKey: ['customer-usage-detail', owner, id],
    queryFn: ({ signal }) => getCustomerUsage(id!, signal),
    enabled: !!owner && !!id,
    retry: false,
  })
  const row = detail.data
  return (
    <>
      <form
        className='flex gap-2'
        onSubmit={(e) => {
          e.preventDefault()
          if (input.trim()) openRequest(input.trim())
        }}
      >
        <Input
          className='max-w-sm'
          value={input}
          maxLength={160}
          onChange={(e) => setInput(e.target.value)}
          aria-label={tr('requestId')}
          placeholder={tr('requestId')}
        />
        <Button variant='outline' disabled={!input.trim()}>
          {tr('request')}
        </Button>
      </form>
      <Dialog
        open={!!id}
        onOpenChange={(open) => {
          if (!open) openRequest()
        }}
      >
        <DialogContent className='max-h-[90dvh] min-w-0 overflow-y-auto sm:max-w-2xl'>
          <DialogHeader>
            <DialogTitle>{tr('request')}</DialogTitle>
          </DialogHeader>
          <p className='font-mono text-xs break-all'>{id}</p>
          {detail.isPending && <p role='status'>{t('common.loading')}</p>}
          {detail.error && <p role='alert'>{detail.error.message}</p>}
          {row && (
            <MetricRows
              className='min-w-0 grid-cols-[minmax(0,1fr)_minmax(0,2fr)] gap-x-4 gap-y-2 [&_dd]:min-w-0 [&_dd]:break-all [&_dd]:whitespace-normal'
              entries={[
                [tr('key'), row.context?.key_name ?? row.api_key_id],
                ...(
                  [
                    'reasoning_effort',
                    'endpoint',
                    'ip',
                    'group_name',
                    'transport',
                    'billing_unit',
                    'funding',
                    'user_agent',
                  ] as const
                ).map((key): [string, string] => {
                  const value = row.context?.[key]
                  return [
                    tr(key),
                    value &&
                    ['transport', 'billing_unit', 'funding'].includes(key)
                      ? tr('values.' + value)
                      : value || '—',
                  ]
                }),
                [tr('outputRate'), outputRate(row)],
                [tr('model'), row.public_model_id ?? '—'],
                [tr('status'), tr('outcomes.' + row.outcome)],
                [tr('time'), format.date(row.started_at)],
                [
                  tr('completed'),
                  row.completed_at ? format.date(row.completed_at) : '—',
                ],
                [tr('firstToken'), format.duration(row.first_token_ms)],
                [tr('duration'), format.duration(row.latency_ms)],
                [tr('input'), format.number(row.input_tokens)],
                [tr('output'), format.number(row.output_tokens)],
                [tr('cacheRead'), format.number(row.cached_input_tokens)],
                [tr('cacheWrite'), format.number(row.cache_write_input_tokens)],
                [tr('reasoning'), format.number(row.reasoning_output_tokens)],
                [
                  'HTTP',
                  row.client_status_code == null
                    ? '—'
                    : String(row.client_status_code),
                ],
                [
                  t('customerAccess.billing'),
                  row.retail_state
                    ? tr('billingStates.' + row.retail_state)
                    : '—',
                ],
                [tr('charge'), format.money(row.retail_charge_usd)],
              ]}
            />
          )}
          <Button
            variant='outline'
            disabled={detail.isFetching}
            onClick={() => void detail.refetch()}
          >
            {tr('refresh')}
          </Button>
        </DialogContent>
      </Dialog>
    </>
  )
}
