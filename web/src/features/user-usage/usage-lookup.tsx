import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Search } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { getCustomerUsage } from '@/api/customer-usage'
import { QueryState } from '@/components/query-state'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { useUsageFormat } from './format'
import { MetricRows } from './metric-rows'

const fieldsClass = 'min-w-0 grid-cols-[minmax(0,2fr)_minmax(0,3fr)] gap-x-4 gap-y-2 [&_dd]:min-w-0 [&_dd]:wrap-anywhere [&_dd]:whitespace-normal'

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
  const translated = (value?: string | null) => value ? tr('values.' + value) : '—'
  const billingMode = (value?: string | null) => value ? t('usage.fundingSources.' + value) : '—'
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
        className='flex w-full min-w-0 gap-2 sm:w-48'
        onSubmit={(e) => {
          e.preventDefault()
          if (input.trim()) openRequest(input.trim())
        }}
      >
        <Input
          className='h-8 min-w-0 max-sm:h-11'
          value={input}
          maxLength={160}
          onChange={(e) => setInput(e.target.value)}
          aria-label={tr('requestId')}
          placeholder={tr('requestId')}
        />
        <Button
          type='submit'
          variant='outline'
          size='icon-sm'
          className='max-sm:size-11'
          aria-label={tr('request')}
          title={tr('request')}
          disabled={!input.trim()}
        >
          <Search aria-hidden='true' />
        </Button>
      </form>
      <Dialog
        open={!!id}
        onOpenChange={(open) => {
          if (!open) openRequest()
        }}
      >
        <DialogContent fixedHeight className='min-w-0 sm:max-w-2xl'>
          <DialogHeader>
            <DialogTitle>{tr('request')}</DialogTitle>
          </DialogHeader>
          <div className='min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain'>
            <p className='font-mono text-xs break-all'>{id}</p>
            {detail.isPending && <QueryState />}
            {detail.error && <QueryState error={detail.error} retry={detail.refetch} busy={detail.isFetching} />}
            {row && (
              <>
                <MetricRows className={fieldsClass} entries={[
                  [tr('model'), row.public_model_id ?? '—'],
                  [tr('charge'), format.money(row.retail_charge_usd)],
                  [tr('duration'), format.duration(row.latency_ms)],
                  [tr('outcome'), tr('outcomes.' + row.outcome)],
                ]} />
                <h3 className='border-t pt-3 text-sm font-semibold'>{t('usage.ingress')}</h3>
                <MetricRows className={fieldsClass} entries={[
                  [tr('key'), row.context?.key_name ?? row.api_key_id],
                  [tr('group_name'), row.context?.group_name ?? '—'],
                  [tr('reasoning_effort'), row.context?.reasoning_effort ?? '—'],
                  [tr('endpoint'), row.context?.endpoint ?? '—'],
                  [tr('transport'), translated(row.context?.transport)],
                  [tr('host'), row.context?.host ?? '—'],
                  ['HTTP', String(row.client_status_code ?? '—')],
                  [tr('ip'), row.context?.ip ?? '—'],
                  [tr('user_agent'), row.context?.user_agent ?? '—'],
                ]} />
                <h3 className='border-t pt-3 text-sm font-semibold'>{tr('tokenDetails')}</h3>
                <MetricRows className={fieldsClass} entries={[
                  [tr('totalTokens'), format.number(row.total_tokens)],
                  [tr('input'), format.number(row.input_tokens)],
                  [tr('output'), format.number(row.output_tokens)],
                  [tr('cacheRead'), format.number(row.cached_input_tokens)],
                  [tr('cacheWrite'), format.number(row.cache_write_input_tokens)],
                  [tr('reasoning'), format.number(row.reasoning_output_tokens)],
                ]} />
                <h3 className='border-t pt-3 text-sm font-semibold'>{tr('latency')}</h3>
                <MetricRows className={fieldsClass} entries={[
                  [tr('time'), format.date(row.started_at)],
                  [tr('completed'), row.completed_at ? format.date(row.completed_at) : '—'],
                  [tr('firstToken'), format.duration(row.first_token_ms)],
                  [tr('outputRate'), format.outputRate(row) ?? '—'],
                ]} />
                <h3 className='border-t pt-3 text-sm font-semibold'>{tr('chargeDetails')}</h3>
                <MetricRows className={fieldsClass} entries={[
                  [tr('billingMode'), billingMode(row.context?.funding)],
                  [t('usage.billingState'), row.retail_state ? tr('billingStates.' + row.retail_state) : '\u2014'],
                ]} />
              </>
            )}
          </div>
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
