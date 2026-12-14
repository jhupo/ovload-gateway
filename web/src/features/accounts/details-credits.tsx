import { useTranslation } from 'react-i18next'
import type { AccountResetCredit, AccountResetCredits, UpstreamAccount } from '@/api/upstream-accounts'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { QuotaWindows } from './presentation'
import { useAccountFormat } from './details-format'

export function ResetCredits({
  account,
  data,
  pending,
  onSelect,
  canManage,
}: {
  account: UpstreamAccount
  data: AccountResetCredits | undefined
  pending?: { creditId?: string | null; inFlight: boolean }
  onSelect: (credit: AccountResetCredit) => void
  canManage: boolean
}) {
  const { t } = useTranslation()
  const f = useAccountFormat()
  const pendingCredit = pending
    ? (data?.credits.find(
        (credit) => credit.id === pending.creditId
      ) ?? {
        id: pending.creditId ?? '',
        title: null,
        status: null,
        expiresAt: null,
        expiresAtDisplay: null,
        resetType: null,
      })
    : null
  return (
    <div className='space-y-5'>
      <div className='space-y-3 rounded-lg border p-4'>
        <QuotaWindows account={account} columns />
      </div>
      <section className='rounded-lg border'>
        <div className='flex flex-wrap items-center justify-between gap-2 border-b p-4'>
          {/* ai-design-check-ignore-next-line use-shared-looks -- Existing shadcn-admin semantic heading; this project has no Heading component. */}
          <h3 className='text-sm font-semibold'>
            {t('accounts.resetCredits')}
          </h3>
          <Badge variant='secondary'>
            {data
              ? t('accounts.availableCount', { count: data.availableCount })
              : t('accounts.resetCountUnknown')}
          </Badge>
        </div>
        <div className='divide-y'>
          {pendingCredit && (
            <div className='flex flex-wrap items-center justify-between gap-3 p-4'>
              <span role='status' className='text-sm text-muted-foreground'>
                {t('accounts.resetUncertain')}
              </span>
              <Button
                variant='outline'
                size='sm'
                disabled={
                  !canManage ||
                  !account.capabilities.consumeResetCredit ||
                  pending?.inFlight
                }
                onClick={() => onSelect(pendingCredit)}
              >
                {t('upstreamAccounts.retry')}
              </Button>
            </div>
          )}
          {!data?.credits.length && (
            <div className='p-4 text-sm text-muted-foreground'>
              {t(data ? 'common.no_data' : 'featureAvailability.unavailable')}
            </div>
          )}
          {data?.credits.map((credit) => (
            <div
              key={credit.id}
              className='flex items-center justify-between gap-3 p-4'
            >
              <div className='min-w-0 space-y-1'>
                <div className='text-sm font-medium break-words'>
                  {credit.title ?? credit.resetType ?? t('accounts.fullReset')}
                </div>
                <div className='text-xs text-muted-foreground tabular-nums'>
                  {t('accounts.expires')} {f.date(credit.expiresAt)}
                </div>
                {credit.status && (
                  <Badge variant='outline'>{credit.status}</Badge>
                )}
              </div>
              <Button
                variant='outline'
                size='sm'
                disabled={
                  !canManage ||
                  !account.capabilities.consumeResetCredit ||
                  !!pending
                }
                onClick={() => onSelect(credit)}
              >
                {t('accounts.useReset')}
              </Button>
            </div>
          ))}
        </div>
      </section>
      <div className='flex justify-between gap-3 rounded-lg bg-muted/40 p-4 text-sm'>
        <span>{t('accounts.creditPoints')}</span>
        <strong className='min-w-0 break-all tabular-nums'>
          {account.quota.credits?.balance ?? f.unknown}
        </strong>
      </div>
    </div>
  )
}
