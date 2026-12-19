import { useState, type ComponentProps } from 'react'
import { useQuery } from '@tanstack/react-query'
import type { ColumnDef } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import {
  referralRebateStatus,
  type ReferralCursor,
  type ReferralHistoryKind,
  type ReferralHistoryPage,
} from '@/api/contracts/engagement'
import { readReferralHistory, referralKeys } from '@/api/referrals'
import { useRecordFormat } from '@/hooks/use-record-format'
import { Badge } from '@/components/ui/badge'
import { DataTableFrame } from '@/components/data-table'
import { CursorPagination } from '@/components/data-table/pagination'
import type { ServerFilters } from '@/components/data-table/server-state'
import { EmptyState } from '@/components/empty-state'
import { QueryState } from '@/components/query-state'
import { RecordFields, RecordSummary } from '@/components/record-summary'

type SessionProps = { sessionId: string | undefined; active: boolean }

type HistoryRecord<K extends ReferralHistoryKind> =
  ReferralHistoryPage<K>['items'][number]

function ReferralHistory<K extends ReferralHistoryKind>({
  sessionId,
  active,
  kind,
  columns,
  mobile,
  facetedFilters,
  searchPlaceholder,
}: SessionProps & {
  kind: K
  columns: ColumnDef<HistoryRecord<NoInfer<K>>>[]
} & Pick<
    ComponentProps<typeof DataTableFrame<HistoryRecord<NoInfer<K>>>>,
    'mobile' | 'facetedFilters' | 'searchPlaceholder'
  >) {
  const { t } = useTranslation()
  const [filters, setFilters] = useState<ServerFilters>({ search: '', columns: [] })
  const [cursors, setCursors] = useState<ReferralCursor[]>([])
  const [pageSize, setPageSize] = useState(10)
  const statuses = referralRebateStatus
    .array()
    .safeParse(filters.columns.find(({ id }) => id === 'status')?.value)
  const status =
    statuses.success && statuses.data.length === 1
      ? statuses.data[0]
      : undefined
  const search = Array.from(filters.search.trim()).slice(0, 100).join('')
  const cursor = cursors.at(-1)
  const query = useQuery({
    queryKey: [
      ...referralKeys.history(sessionId, kind),
      search,
      status,
      pageSize,
      cursor,
    ],
    queryFn: ({ signal }) =>
      readReferralHistory({ sessionId, kind, search, status, cursor, pageSize, signal }),
    enabled: active && !!sessionId,
    refetchInterval: 15000,
  })
  return (
    <>
      {query.isRefetchError && (
        <QueryState
          error={query.error}
          retry={query.refetch}
          busy={query.isFetching}
        />
      )}
      <DataTableFrame<HistoryRecord<K>>
        columnSizing='content'
        data={query.data?.items ?? []}
        columns={columns}
        source={{
          kind: 'cursor',
          pagination: { pageIndex: cursors.length, pageSize },
          filterState: filters,
          onFilterChange: (next) => {
            setFilters(next)
            setCursors([])
          },
        }}
        loading={query.isPending}
        error={
          query.isLoadingError ? (
            <QueryState
              error={query.error}
              retry={query.refetch}
              busy={query.isFetching}
            />
          ) : undefined
        }
        empty={<EmptyState title={t('data_table.no_results')} />}
        className='gap-3 max-sm:[&_[data-slot=table-filters]>input]:min-w-32 max-sm:[&_[data-slot=table-filters]>input]:flex-1 [&_[data-slot=table-filters]>input]:text-ellipsis [&_td]:px-2 [&_td]:py-2.5 [&_td]:wrap-anywhere [&_th]:px-2 [&_th]:wrap-anywhere [&_th]:whitespace-normal'
        mobile={mobile}
        label={t(`personalReferrals.${kind}`)}
        searchPlaceholder={searchPlaceholder}
        facetedFilters={facetedFilters}
        pagination={
          <CursorPagination
            cursors={cursors}
            nextCursor={query.data?.nextCursor}
            onCursorsChange={setCursors}
            pageSize={pageSize}
            onPageSizeChange={setPageSize}
            disabled={query.isPending}
          />
        }
      />
    </>
  )
}

type Invitation = HistoryRecord<'invitations'>
type Rebate = HistoryRecord<'rebates'>
type Transfer = HistoryRecord<'transfers'>

export function InvitationRecords(props: SessionProps) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`personalReferrals.${key}`)
  const format = useRecordFormat()
  const registered = t('personalReferrals.registered')
  const columns: ColumnDef<Invitation>[] = [
    {
      accessorKey: 'invitee',
      enableHiding: false,
      header: tr('invitee'),
      cell: ({ row }) => (
        <span className='font-medium wrap-anywhere'>
          {row.original.invitee}
        </span>
      ),
    },
    {
      accessorKey: 'id',
      meta: { label: tr('invitationId') },
      header: tr('invitationId'),
      cell: ({ row }) => (
        <span
          title={row.original.id}
          className='block truncate font-mono text-xs text-muted-foreground select-all'
        >
          {row.original.id}
        </span>
      ),
    },
    {
      accessorKey: 'registeredAt',
      meta: { label: registered },
      header: registered,
      cell: ({ row }) => (
        <time
          dateTime={row.original.registeredAt}
          className='text-xs text-muted-foreground tabular-nums'
        >
          {format.date(row.original.registeredAt)}
        </time>
      ),
    },
  ]
  return (
    <ReferralHistory
      {...props}
      kind='invitations'
      columns={columns}
      mobile={(record) => (
        <>
          <RecordSummary
            title={record.invitee}
            description={
              <time dateTime={record.registeredAt}>
                {format.date(record.registeredAt)}
              </time>
            }
          />
          <RecordFields fields={[[tr('invitationId'), record.id]]} />
        </>
      )}
      searchPlaceholder={tr('searchInvitations')}
    />
  )
}

export function RebateRecords(props: SessionProps) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`personalReferrals.${key}`)
  const format = useRecordFormat()
  const recorded = t('personalReferrals.time')
  const statusBadge = (status: Rebate['status']) => (
    <Badge
      variant='outline'
      className={`border-transparent font-normal ${status === 'frozen' ? 'bg-badge-warning text-badge-warning-foreground' : 'bg-badge-success text-badge-success-foreground'}`}
    >
      {tr(status)}
    </Badge>
  )
  const amount = (cents: number) => (
    <span className='font-medium text-emerald-600 tabular-nums dark:text-emerald-400'>
      +{format.money(cents)}
    </span>
  )
  const columns: ColumnDef<Rebate>[] = [
    {
      accessorKey: 'id',
      enableHiding: false,
      size: 130,
      header: tr('rebateId'),
      cell: ({ row }) => (
        <span
          title={row.original.id}
          className='block truncate font-mono text-xs select-all'
          dir='rtl'
        >
          <bdi>{row.original.id}</bdi>
        </span>
      ),
    },
    {
      accessorKey: 'invitee',
      size: 153,
      meta: { label: tr('invitee'), tdClassName: 'wrap-anywhere' },
      header: tr('invitee'),
    },
    {
      accessorKey: 'purchaseCents',
      size: 122,
      meta: { label: tr('purchase'), className: 'text-end' },
      header: tr('purchase'),
      cell: ({ row }) => (
        <span className='tabular-nums'>
          {format.money(row.original.purchaseCents)}
        </span>
      ),
    },
    {
      accessorKey: 'rebateCents',
      size: 111,
      meta: { label: tr('rebate'), className: 'text-end' },
      header: tr('rebate'),
      cell: ({ row }) => amount(row.original.rebateCents),
    },
    {
      accessorKey: 'status',
      size: 103,
      meta: { label: tr('status'), className: 'text-center' },
      header: tr('status'),
      cell: ({ row }) => statusBadge(row.original.status),
    },
    {
      accessorKey: 'createdAt',
      size: 178,
      meta: { label: recorded },
      header: recorded,
      cell: ({ row }) => (
        <time
          dateTime={row.original.createdAt}
          className='text-xs text-muted-foreground tabular-nums'
        >
          {format.date(row.original.createdAt)}
        </time>
      ),
    },
  ]
  return (
    <ReferralHistory
      {...props}
      kind='rebates'
      columns={columns}
      mobile={(record) => (
        <>
          <RecordSummary
            title={record.invitee}
            description={
              <time dateTime={record.createdAt}>
                {format.date(record.createdAt)}
              </time>
            }
            action={
              <div className='flex flex-col items-end gap-1'>
                {amount(record.rebateCents)}
                {statusBadge(record.status)}
              </div>
            }
          />
          <RecordFields
            fields={[
              [tr('rebateId'), record.id],
              [tr('purchase'), format.money(record.purchaseCents)],
            ]}
          />
        </>
      )}
      searchPlaceholder={tr('searchRebates')}
      facetedFilters={[
        {
          columnId: 'status',
          selectionMode: 'single',
          title: tr('status'),
          options: referralRebateStatus.options.map((value) => ({
            value,
            label: tr(value),
          })),
        },
      ]}
    />
  )
}

export function TransferRecords(props: SessionProps) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`personalReferrals.${key}`)
  const format = useRecordFormat()
  const recorded = t('personalReferrals.time')
  const columns: ColumnDef<Transfer>[] = [
    {
      accessorKey: 'id',
      enableHiding: false,
      header: tr('transferId'),
      cell: ({ row }) => (
        <span
          title={row.original.id}
          className='block truncate font-mono text-xs select-all'
          dir='rtl'
        >
          <bdi>{row.original.id}</bdi>
        </span>
      ),
    },
    {
      accessorKey: 'amountCents',
      meta: { label: tr('transferAmount'), className: 'text-end' },
      header: tr('transferAmount'),
      cell: ({ row }) => (
        <span className='font-medium tabular-nums'>
          {format.money(row.original.amountCents)}
        </span>
      ),
    },
    {
      accessorKey: 'createdAt',
      size: 178,
      meta: { label: recorded },
      header: recorded,
      cell: ({ row }) => (
        <time
          dateTime={row.original.createdAt}
          className='text-xs text-muted-foreground tabular-nums'
        >
          {format.date(row.original.createdAt)}
        </time>
      ),
    },
  ]
  return (
    <ReferralHistory
      {...props}
      kind='transfers'
      columns={columns}
      mobile={(record) => (
        <>
          <RecordSummary
            title={format.money(record.amountCents)}
            description={
              <time dateTime={record.createdAt}>
                {format.date(record.createdAt)}
              </time>
            }
          />
          <RecordFields fields={[[tr('transferId'), record.id]]} />
        </>
      )}
      searchPlaceholder={tr('searchTransfers')}
    />
  )
}
