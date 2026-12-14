import type { ColumnDef } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import type { LotteryRound } from '@/api/contracts/engagement'
import { Badge } from '@/components/ui/badge'
import { DataTableColumnHeader, DataTableFrame } from '@/components/data-table'
import { EmptyState } from '@/components/empty-state'
import { RecordFields, RecordSummary } from '@/components/record-summary'

export function RoundsTable({ rounds, loading }: { rounds: LotteryRound[]; loading: boolean }) {
  const { t, i18n } = useTranslation()
  const reward = (cents: number) =>
    new Intl.NumberFormat(i18n.language, {
      style: 'currency',
      currency: 'USD',
      currencyDisplay: 'narrowSymbol',
    }).format(cents / 100)
  const date = (value: string) =>
    new Intl.DateTimeFormat(i18n.language, {
      timeZone: 'UTC',
      dateStyle: 'short',
      timeStyle: 'short',
      hourCycle: 'h23',
    }).format(new Date(value)) + ' UTC'
  const status = (round: LotteryRound) => (
    <Badge
      variant='outline'
      className={round.status === 'cancelled'
        ? 'border-transparent bg-muted text-muted-foreground'
        : 'border-transparent bg-badge-success text-badge-success-foreground'}
    >
      {t(round.status === 'cancelled' ? 'lottery.cancelled' : 'lottery.completed')}
    </Badge>
  )
  const columns: ColumnDef<LotteryRound>[] = [
      {
        accessorKey: 'id',
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t('lottery.round')} />
        ),
        cell: ({ row }) => (
          <span className='font-medium tabular-nums'>#{row.original.id}</span>
        ),
        meta: { label: t('lottery.round') },
      },
      {
        accessorKey: 'participants',
        header: ({ column }) => (
          <DataTableColumnHeader
            column={column}
            title={t('lottery.participants')}
          />
        ),
        meta: { label: t('lottery.participants') },
      },
      {
        accessorKey: 'winners',
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t('lottery.winners')} />
        ),
        meta: { label: t('lottery.winners') },
      },
      {
        accessorKey: 'rewardCents',
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t('lottery.reward')} />
        ),
        cell: ({ row }) => reward(row.original.rewardCents),
        meta: { label: t('lottery.reward') },
      },
      {
        accessorKey: 'drawnAt',
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t('lottery.drawnAt')} />
        ),
        cell: ({ row }) => (
          <time dateTime={row.original.drawnAt} className='text-muted-foreground'>
            {date(row.original.drawnAt)}
          </time>
        ),
        meta: { label: t('lottery.drawnAt') },
      },
      {
        id: 'status',
        header: t('lottery.status'),
        enableSorting: false,
        cell: ({ row }) => status(row.original),
        meta: { label: t('lottery.status') },
      },
  ]
  return (
    <DataTableFrame
      data={rounds}
      columns={columns}
      label={t('lottery.pastRounds')}
      loading={loading}
      empty={rounds.length ? undefined : (
        <EmptyState
          title={t('data_table.no_results')}
          description={i18n.language.startsWith('en') ? 'Completed and cancelled rounds appear here.' : '已完成和已取消的轮次将显示在这里。'}
        />
      )}
      testId='lottery-rounds'
      viewportClassName='rounded-lg'
      searchPlaceholder={t('lottery.searchRounds')}
      source={{ kind: 'local', searchText: (round) => String(round.id) }}
      mobile={(round) => (
        <>
          <RecordSummary
            title={t('lottery.roundNumber', { number: round.id })}
            description={<time dateTime={round.drawnAt}>{date(round.drawnAt)}</time>}
            status={status(round)}
          />
          <RecordFields fields={[
              [t('lottery.participants'), round.participants],
              [t('lottery.winners'), round.winners],
              [t('lottery.reward'), reward(round.rewardCents)],
            ]}
          />
        </>
      )}
    />
  )
}
