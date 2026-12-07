import { useRef, useState } from 'react'
import { ArrowRightLeft } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { formatUsd } from '@/lib/usd'
import { useEngagement, type ReferralState } from '@/hooks/use-engagement'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { Main } from '@/components/layout/main'
import { InvitationRecords, RebateRecords, TransferRecords } from './records'

export type UserReferralKind = 'invitations' | 'rebates' | 'transfers'

export function UserReferrals({
  kind = 'invitations',
}: {
  kind?: UserReferralKind
}) {
  const { t, i18n } = useTranslation()
  const state = useEngagement<ReferralState>('referrals')
  const data = state.data
  const [transferring, setTransferring] = useState(false)
  const transferKey = useRef(crypto.randomUUID())
  const tr = (key: string) => t(`personalReferrals.${key}`)
  const unknown = t('featureAvailability.unknown')
  const stats = [
    ['available', data ? formatUsd(data.summary.available, i18n.language) : unknown],
    ['frozenBalance', data ? formatUsd(data.summary.frozen, i18n.language) : unknown],
    ['total', data ? formatUsd(data.summary.total, i18n.language) : unknown],
    ['invited', data ? String(data.summary.invited) : unknown],
  ]
  return (
    <Main id='content'>
      <div
        data-slot='page-heading'
        className='flex flex-wrap items-center justify-between gap-3'
      >
        <h1 className='text-2xl font-semibold'>{tr(kind)}</h1>
        <Button
          variant='outline'
          disabled={!data || Number(data.summary.available) <= 0 || state.busy}
          onClick={() => setTransferring(true)}
        >
          <ArrowRightLeft className='size-4' />
          {tr('transfer')}
        </Button>
      </div>
      <div className='min-w-0 space-y-6'>
        {state.isError && !data && (
          <div
            role='alert'
            className='flex flex-wrap items-center justify-between gap-3 rounded-lg border border-destructive/30 bg-destructive/5 px-4 py-3 text-sm'
          >
            <span className='text-destructive'>
              {state.error?.message || t('featureAvailability.unavailable')}
            </span>
            <Button
              type='button'
              size='sm'
              variant='outline'
              disabled={state.isFetching}
              onClick={() => void state.refresh()}
            >
              {t('common.retry', { defaultValue: '重试' })}
            </Button>
          </div>
        )}
        <section
          className='space-y-3'
          aria-label={tr('overview')}
          aria-busy={state.isPending && !data}
        >
          <dl className='grid grid-cols-2 gap-3 sm:grid-cols-4'>
            {stats.map(([key, value]) => (
              <Card key={key} className='min-w-0 gap-2 p-3 sm:p-4'>
                <dt className='text-xs text-muted-foreground'>{tr(key)}</dt>
                <dd
                  className='text-xl font-semibold break-words tabular-nums'
                  data-testid={`referral-${key}`}
                >
                  {state.isPending && !data ? (
                    <Skeleton
                      className='h-6 w-16 motion-reduce:animate-none'
                      role='status'
                      aria-label={t('common.loading')}
                    />
                  ) : (
                    value
                  )}
                </dd>
              </Card>
            ))}
          </dl>
          <dl className='flex flex-wrap gap-x-6 gap-y-2 text-xs'>
            <div className='flex gap-2'>
              <dt className='text-muted-foreground'>{tr('rate')}</dt>
              <dd className='font-medium tabular-nums'>
                {data ? `${data.rate}%` : unknown}
              </dd>
            </div>
            <div className='flex gap-2'>
              <dt className='text-muted-foreground'>{tr('freeze')}</dt>
              <dd className='font-medium tabular-nums'>
                {data ? `${data.freezeHours}h` : unknown}
              </dd>
            </div>
          </dl>
        </section>
        {kind === 'invitations' && <InvitationRecords />}
        {kind === 'rebates' && <RebateRecords />}
        {kind === 'transfers' && <TransferRecords />}
        <ConfirmDialog
          open={transferring}
          onOpenChange={setTransferring}
          isLoading={state.busy}
          title={tr('transfer')}
          desc={t('personalReferrals.transferDescription', {
            amount: formatUsd(data?.summary.available, i18n.language),
          })}
          handleConfirm={async () => {
            try {
              await state.execute({
                op: 'transfer_referral',
                key: transferKey.current,
              })
              setTransferring(false)
              transferKey.current = crypto.randomUUID()
              toast.success(t('identity.saved'))
            } catch {
              /* The request hook displays the error. */
            }
          }}
        />
      </div>
    </Main>
  )
}
