import { RequestErrorToast } from '@/components/request-error-toast'
import { useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import {
  ArrowRightLeft,
  Clock,
  Coins,
  Copy,
  Link2,
  Users,
  Wallet,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  referralHistoryKind,
  type ReferralSummary,
} from '@/api/contracts/engagement'
import { referralSummaryQuery } from '@/api/referrals'
import { useIdentitySession } from '@/stores/identity-session'
import { formatUsd } from '@/lib/usd'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { Main } from '@/components/layout/main'
import { MetricCard } from '@/components/metric-card'
import { QueryState } from '@/components/query-state'
import { useReferralSessionId, useReferralTransfer } from './query'
import { InvitationRecords, RebateRecords, TransferRecords } from './records'

const route = getRouteApi('/_authenticated/user/referrals')
const histories = {
  invitations: InvitationRecords,
  rebates: RebateRecords,
  transfers: TransferRecords,
}

function InvitationBar({ code, rate, freezeHours }: ReferralSummary) {
  const { t } = useTranslation()
  const link = code
    ? `${window.location.origin}/sign-up?ref=${encodeURIComponent(code)}`
    : ''
  async function copy(value: string) {
    try {
      await navigator.clipboard.writeText(value)
      toast.success(t('personalReferrals.copied'))
    } catch {
      toast.error(t('personalReferrals.copyFailed'))
    }
  }
  return (
    <Card className='grid shrink-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-2 gap-y-2 p-3 shadow-none max-sm:py-2 @2xl/referrals:flex @2xl/referrals:flex-row @2xl/referrals:gap-3'>
      <div className='grid min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-1 text-sm @sm/referrals:flex @sm/referrals:gap-1.5 @2xl/referrals:max-w-80'>
        <span className='col-span-2 shrink-0 text-xs text-muted-foreground @sm/referrals:text-sm'>
          {t('personalReferrals.code')}
        </span>
        <code
          aria-label={t('personalReferrals.code')}
          title={code}
          className='min-w-0 text-xs font-semibold break-all select-all @sm/referrals:truncate'
        >
          {code || '—'}
        </code>
        <Button
          size='icon-sm'
          variant='ghost'
          disabled={!code}
          aria-label={t('personalReferrals.copyCode')}
          title={t('personalReferrals.copyCode')}
          onClick={() => void copy(code)}
        >
          <Copy />
        </Button>
      </div>
      <span
        className='hidden min-w-0 flex-1 truncate border-s ps-4 text-xs text-muted-foreground select-all @3xl/referrals:block'
        title={link}
      >
        {link}
      </span>
      <dl className='col-span-2 row-start-2 flex flex-wrap justify-between gap-x-2 gap-y-1 border-t pt-2 text-xs @sm/referrals:gap-x-3 @2xl/referrals:ms-auto @2xl/referrals:shrink-0 @2xl/referrals:border-0 @2xl/referrals:pt-0'>
        <div className='flex gap-1 @sm/referrals:gap-2'>
          <dt className='text-muted-foreground'>
            {t('personalReferrals.rate')}
          </dt>
          <dd className='font-medium tabular-nums'>{rate}%</dd>
        </div>
        <div className='flex gap-1 @sm/referrals:gap-2'>
          <dt className='text-muted-foreground'>
            {t('personalReferrals.freeze')}
          </dt>
          <dd className='font-medium tabular-nums'>
            {t('personalReferrals.hours', { count: Number(freezeHours) })}
          </dd>
        </div>
      </dl>
      <Button
        size='sm'
        disabled={!link}
        aria-label={t('personalReferrals.copyLink')}
        onClick={() => void copy(link)}
      >
        <Link2 />
        {t('personalReferrals.shareLink')}
      </Button>
    </Card>
  )
}

export function UserReferrals() {
  const sessionId = useReferralSessionId()
  return <ReferralPage key={sessionId} sessionId={sessionId} />
}

function ReferralPage({ sessionId }: { sessionId: string | undefined }) {
  const { t, i18n } = useTranslation()
  const { tab = 'rebates' } = route.useSearch()
  const navigate = route.useNavigate()
  const state = useQuery({
    ...referralSummaryQuery(sessionId),
    refetchInterval: 15_000,
  })
  const data = state.data
  const transfer = useReferralTransfer(sessionId)
  const [transferring, setTransferring] = useState(false)
  const transferKey = useRef(crypto.randomUUID())
  const tr = (key: string) => t(`personalReferrals.${key}`)
  const title = (
    <h1 className='text-lg font-semibold min-[360px]:text-xl sm:text-2xl'>{t('sidebar.referrals')}</h1>
  )
  if (!data)
    return (
      <Main fixed>
        <div data-slot='page-heading'>{title}</div>
        <QueryState
          error={state.error}
          retry={state.refetch}
          busy={state.isFetching}
        />
      </Main>
    )

  const canTransfer = !state.isError && Number(data.available) > 0
  const stats = [
    {
      key: 'available',
      icon: Wallet,
      tone: 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400',
      value: formatUsd(data.available, i18n.language),
    },
    {
      key: 'frozenBalance',
      icon: Clock,
      tone: 'bg-amber-500/10 text-amber-600 dark:text-amber-400',
      value: formatUsd(data.frozen, i18n.language),
    },
    {
      key: 'total',
      icon: Coins,
      tone: 'bg-violet-500/10 text-violet-600 dark:text-violet-400',
      value: formatUsd(data.total, i18n.language),
    },
    {
      key: 'invited',
      icon: Users,
      tone: 'bg-cyan-500/10 text-cyan-600 dark:text-cyan-400',
      value: data.invited,
    },
  ]
  return (
    <Main fixed className='gap-3'>
      <div
        data-slot='page-heading'
        className='flex min-w-0 flex-wrap items-center justify-between gap-2'
      >
        {title}
        <Button
          variant='outline'
          aria-label={tr('transfer')}
          disabled={!canTransfer || transfer.isPending}
          onClick={() => setTransferring(true)}
        >
          <ArrowRightLeft className='max-[360px]:hidden' />
          <span className='sm:hidden'>{tr('transferShort')}</span>
          <span className='hidden sm:inline'>{tr('transfer')}</span>
        </Button>
      </div>
      <div className='@container/referrals flex min-h-0 min-w-0 flex-1 flex-col gap-3 lg:overflow-y-auto'>
        {state.isError && (
          <QueryState
            error={state.error}
            retry={state.refetch}
            busy={state.isFetching}
          />
        )}
        <dl
          aria-label={tr('overview')}
          className='grid shrink-0 grid-cols-2 gap-2 @xl/referrals:grid-cols-4 [&_dd]:mt-auto [&_dt]:text-xs @4xl/referrals:[&_dt]:text-sm max-sm:[&>[data-slot=card]]:p-2 sm:[&>[data-slot=card]]:py-2'
        >
          {stats.map(({ key, value, icon: Icon, tone }) => (
            <MetricCard
              key={key}
              label={tr(key)}
              icon={<Icon />}
              iconClassName={tone}
              testId={`referral-${key}`}
              value={value}
            />
          ))}
        </dl>
        {data.enabled ? (
          <InvitationBar {...data} />
        ) : (
          <RequestErrorToast warning message={tr('paused')} />
        )}
        <Tabs
          value={tab}
          onValueChange={(value) =>
            void navigate({
              search: { tab: referralHistoryKind.parse(value) },
              resetScroll: false,
            })
          }
          className='min-w-0 flex-1 gap-3 lg:min-h-56'
        >
          <TabsList
            aria-label={tr('records')}
            className='grid w-full shrink-0 grid-cols-3 sm:w-fit'
          >
            {referralHistoryKind.options.map((kind) => (
              <TabsTrigger
                key={kind}
                value={kind}
                className='min-h-10 px-1 text-xs sm:min-h-8 sm:px-3 sm:text-sm'
              >
                {tr(kind)}
              </TabsTrigger>
            ))}
          </TabsList>
          {referralHistoryKind.options.map((kind) => {
            const Records = histories[kind]
            return (
              <TabsContent
                key={kind}
                value={kind}
                forceMount
                className='min-h-0 min-w-0 flex-col data-[state=active]:flex data-[state=inactive]:hidden'
              >
                <Records sessionId={sessionId} active={tab === kind} />
              </TabsContent>
            )
          })}
        </Tabs>
        <ConfirmDialog
          open={transferring}
          onOpenChange={setTransferring}
          isLoading={transfer.isPending}
          disabled={!canTransfer}
          title={tr('transfer')}
          desc={t('personalReferrals.transferDescription', {
            amount: formatUsd(data.available, i18n.language),
          })}
          handleConfirm={() =>
            transfer.mutate(transferKey.current, {
              onSuccess: () => {
                if (useIdentitySession.getState().session?.id !== sessionId)
                  return
                setTransferring(false)
                transferKey.current = crypto.randomUUID()
                toast.success(tr('transferred'))
              },
            })
          }
        />
      </div>
    </Main>
  )
}
