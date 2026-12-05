import { useState } from 'react'
import { Gift, History, Sparkles, Trophy } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { useEngagement, type LotteryState } from '@/hooks/use-engagement'
import { useUserWorkspace } from '@/hooks/use-user-workspace'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Progress } from '@/components/ui/progress'
import { Separator } from '@/components/ui/separator'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { ProfileDropdown } from '@/components/profile-dropdown'
import { RoundsTable } from './rounds-table'

export function Lottery() {
  const state = useEngagement<LotteryState>('lottery')
  const current = state.data?.current
  const recentWinners = state.data?.winners ?? []
  const personalWinnings = state.data?.personalWinnings ?? []
  const [challenge, setChallenge] = useState<{
    id: string
    image: string
    round: number
  } | null>(null)
  const [answer, setAnswer] = useState('')
  async function join() {
    if (!current) return
    try {
      if (current.humanVerification) {
        const value = (await state.execute({
          op: 'lottery_challenge',
          round_id: current.id,
        })) as { id: string; image: string }
        setChallenge({ ...value, round: current.id })
        setAnswer('')
      } else {
        await state.execute({ op: 'join_lottery', round_id: current.id })
        toast.success(t('lottery.joined'))
      }
    } catch {
      /* The request hook displays the error. */
    }
  }
  const { t, i18n } = useTranslation()
  const user = useUserWorkspace()
  const tr = (key: string) => t(`lottery.${key}`)
  const reward = (cents: number) =>
    new Intl.NumberFormat(i18n.language, {
      style: 'currency',
      currency: 'USD',
      currencyDisplay: 'narrowSymbol',
    }).format(cents / 100)
  const date = (value: string) =>
    new Intl.DateTimeFormat(i18n.language, {
      timeZone: 'UTC',
      dateStyle: 'medium',
    }).format(new Date(value))
  return (
    <>
      {!user && (
        <Header fixed className='bg-background'>
          <ProfileDropdown />
        </Header>
      )}
      <Main id='content' className='@container/lottery flex-1'>
        <div
          data-slot='page-heading'
          className='flex flex-wrap items-center gap-3'
        >
          <h1 className='text-2xl font-semibold'>{tr('title')}</h1>
        </div>
        <div className='grid min-w-0 gap-5 @4xl/lottery:grid-cols-[minmax(0,1.5fr)_minmax(0,1fr)]'>
          <Card
            className='min-w-0 gap-0 rounded-lg py-0 shadow-none'
            data-testid='lottery-current'
          >
            <div className='flex flex-wrap items-center justify-between gap-3 border-b px-4 py-4 sm:px-5'>
              <div className='flex items-center gap-3'>
                <span className='flex size-9 items-center justify-center rounded-md bg-primary/10 text-primary'>
                  <Gift aria-hidden='true' className='size-5' />
                </span>
                <h2 className='text-base font-semibold'>
                  {tr('currentRound')}
                </h2>
              </div>
              {current && <Badge variant='outline'>#{current.id}</Badge>}
            </div>
            {!current ? (
              <div role='status' className='space-y-3 p-5 text-sm text-muted-foreground'>
                {state.error ? <>
                  <p>{state.error.message}</p>
                  <Button variant='outline' onClick={() => void state.refresh()}>{t('identity.retry')}</Button>
                </> : state.isPending ? t('common.loading') : tr('noActiveRound')}
              </div>
            ) : <div className='flex flex-1 flex-col gap-5 p-4 sm:p-5'>
              <dl className='flex items-start justify-between gap-3'>
                {(
                  [
                    [
                      'reward',
                      current ? reward(current.rewardCents) : '—',
                    ],
                    ['winners', current ? current.winnerCount : '—'],
                    ['target', current ? current.participantTarget : '—'],
                    [
                      'eligibility',
                      current
                        ? new Intl.NumberFormat(i18n.language, {
                            style: 'currency',
                            currency: 'CNY',
                            maximumFractionDigits: 2,
                          }).format(current.minimumRechargeCents / 100)
                        : '—',
                    ],
                  ] as const
                ).map(([key, val], idx) => (
                  <div
                    key={key}
                    className={
                      idx === 0
                        ? 'min-w-0 space-y-1.5 text-left'
                        : idx === 3
                          ? 'min-w-0 space-y-1.5 text-right'
                          : 'min-w-0 space-y-1.5 text-center'
                    }
                  >
                    <dt className='truncate text-xs text-muted-foreground'>
                      {tr(key)}
                    </dt>
                    <dd className='text-base font-semibold tabular-nums sm:text-xl'>
                      {val}
                    </dd>
                  </div>
                ))}
              </dl>
              <Separator />
              <div className='flex items-center gap-3'>
                <Progress
                  value={
                    current
                      ? (current.participants / current.participantTarget) * 100
                      : 0
                  }
                  aria-label={tr('progress')}
                  className='h-2 flex-1 rounded-full'
                />
                <span className='shrink-0 text-xs text-muted-foreground tabular-nums'>
                  {current
                    ? `${current.participants} / ${current.participantTarget}`
                    : '0 / —'}
                </span>
              </div>
              <div className='mt-auto flex flex-wrap items-center justify-between gap-3 border-t pt-4'>
                <span className='text-xs text-muted-foreground'>
                  {current?.joined ? tr('joined') : ''}
                </span>
                <Button
                  disabled={!user || !current || current.joined || state.busy}
                  onClick={() => void join()}
                  className='min-w-28'
                >
                  <Sparkles aria-hidden='true' className='size-4' />
                  {tr('join')}
                </Button>
              </div>
            </div>}
          </Card>
          <section aria-labelledby='recent-winners' className='min-w-0'>
            <div className='flex h-16 items-center justify-between gap-3 border-b'>
              <h2
                id='recent-winners'
                className='flex items-center gap-2 text-sm font-semibold'
              >
                <Trophy
                  aria-hidden='true'
                  className='size-4 text-muted-foreground'
                />
                {tr('recentWinners')}
              </h2>
            </div>
            <ul className='divide-y' data-testid='recent-winners-list'>
              {recentWinners.map((winner, index) => (
                <li key={winner.id} className='flex items-center gap-3 py-4'>
                  <span className='w-5 text-xs text-muted-foreground tabular-nums'>
                    {String(index + 1).padStart(2, '0')}
                  </span>
                  <span className='flex size-8 shrink-0 items-center justify-center rounded-md bg-muted text-xs font-medium uppercase'>
                    {winner.name.slice(0, 1)}
                  </span>
                  <span className='min-w-0 flex-1 truncate text-sm'>
                    {winner.name}
                  </span>
                  <span className='text-sm font-semibold text-badge-success-foreground tabular-nums'>
                    +{reward(winner.rewardCents)}
                  </span>
                </li>
              ))}
              {!recentWinners.length && (
                <li className='py-12 text-center text-sm text-muted-foreground'>
                  {t('data_table.no_results')}
                </li>
              )}
            </ul>
          </section>
        </div>
        <section aria-labelledby='my-winnings' className='min-w-0 space-y-4'>
          <div className='flex flex-wrap items-center justify-between gap-3 border-b py-3'>
            <h2
              id='my-winnings'
              className='flex items-center gap-2 text-sm font-semibold'
            >
              <Gift
                aria-hidden='true'
                className='size-4 text-muted-foreground'
              />
              {tr('myWinnings')}
            </h2>
          </div>
          <ul
            className='grid gap-3 @2xl/lottery:grid-cols-2'
            data-testid='personal-winnings-list'
          >
            {personalWinnings.map((win) => (
              <li
                key={win.id}
                className='flex items-center justify-between gap-3 rounded-lg border px-4 py-3'
              >
                <div className='space-y-1'>
                  <p className='text-sm font-medium'>
                    {t('lottery.roundNumber', { number: win.id })}
                  </p>
                  <p className='text-xs text-muted-foreground'>
                    {date(win.drawnAt)} UTC
                  </p>
                </div>
                <div className='space-y-1 text-end'>
                  <p className='text-base font-semibold text-badge-success-foreground tabular-nums'>
                    +{reward(win.rewardCents)}
                  </p>
                  <p className='text-xs text-muted-foreground'>
                    {tr('credited')}
                  </p>
                </div>
              </li>
            ))}
            {!personalWinnings.length && (
              <li className='col-span-full py-8 text-center text-sm text-muted-foreground'>
                {t('data_table.no_results')}
              </li>
            )}
          </ul>
        </section>
        <section aria-labelledby='past-rounds' className='min-w-0 space-y-4'>
          <div className='border-b py-3'>
            <h2
              id='past-rounds'
              className='flex items-center gap-2 text-sm font-semibold'
            >
              <History
                aria-hidden='true'
                className='size-4 text-muted-foreground'
              />
              {tr('pastRounds')}
            </h2>
          </div>
          <RoundsTable />
        </section>
      </Main>
      <Dialog
        open={!!challenge}
        onOpenChange={(open) => {
          if (!open) setChallenge(null)
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{tr('verificationTitle')}</DialogTitle>
          </DialogHeader>
          {challenge && (
            <img
              width={180}
              height={55}
              alt={tr('verificationImage')}
              src={challenge.image}
            />
          )}
          <Input
            aria-label={tr('verificationAnswer')}
            value={answer}
            maxLength={6}
            onChange={(e) => setAnswer(e.target.value)}
          />
          <Button
            disabled={state.busy || answer.length !== 6}
            onClick={async () => {
              if (!challenge) return
              try {
                await state.execute({
                  op: 'join_lottery',
                  round_id: challenge.round,
                  challenge_id: challenge.id,
                  answer,
                })
                setChallenge(null)
                toast.success(tr('joined'))
              } catch {
                setChallenge(null)
              }
            }}
          >
            {tr('join')}
          </Button>
        </DialogContent>
      </Dialog>
    </>
  )
}
