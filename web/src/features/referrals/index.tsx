import { useMemo, useRef, useState } from 'react'
import {
  type ColumnDef,
  type SortingState,
  type VisibilityState,
  flexRender,
  getCoreRowModel,
  getPaginationRowModel,
  getSortedRowModel,
  useReactTable,
} from '@tanstack/react-table'
import { Link } from '@tanstack/react-router'
import { Coins, Download, ListFilter, Users, X } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { addCalendarDays, calendarDayStart } from '@/lib/calendar'
import { downloadCsv } from '@/lib/csv'
import { useEngagementQuery } from '@/hooks/use-engagement'
import { useErrorToast } from '@/hooks/use-error-toast'
import { useRecordFormat } from '@/hooks/use-record-format'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import {
  DataTableColumnHeader,
  DataTablePagination,
} from '@/components/data-table'
import { DataTableRows } from '@/components/data-table/rows'
import { DataTableToolbarLayout } from '@/components/data-table/toolbar-layout'
import { DataTableViewOptions } from '@/components/data-table/view-options'
import { TableViewport } from '@/components/data-table/viewport'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { DateFilter } from '@/components/date-filter'
import { MetricCard } from '@/components/metric-card'
import { QueryState } from '@/components/query-state'
import {
  ledgers as emptyLedgers,
  type RecordKind,
  type Person,
  type LedgerRow,
  type ManagementReferralDetail,
} from './data'

function Records({
  kind,
  onPerson,
}: {
  kind: RecordKind
  onPerson: (person: Person, button: HTMLButtonElement) => void
}) {
  const { t, i18n } = useTranslation()
  const timeZone = useSiteTimezone()
  const { date } = useRecordFormat()
  const tr = (k: string) => t(`referrals.${k}`)
  const [query, setQuery] = useState(''),
    [from, setFrom] = useState(''),
    [to, setTo] = useState('')
  const [sorting, setSorting] = useState<SortingState>([]),
    [visibility, setVisibility] = useState<VisibilityState>({})
  const invalid = Boolean(from && to && from > to)
  const state = useEngagementQuery<Record<RecordKind, LedgerRow[]>>('referrals')
  const ledgers = state.data ?? emptyLedgers
  const loading = state.isPending && !state.data
  useErrorToast(invalid ? tr('invalidRange') : undefined, 'referral-range')
  const money = (n: number, currency = 'USD') =>
    new Intl.NumberFormat(i18n.language, {
      style: 'currency',
      currency,
      currencyDisplay: 'narrowSymbol',
    }).format(n / 100)
  const dateBounds = useMemo(
    () => ({
      start: from ? calendarDayStart(from, timeZone) : -Infinity,
      end: to ? calendarDayStart(addCalendarDays(to, 1), timeZone) : Infinity,
    }),
    [from, to, timeZone]
  )
  const data = useMemo(() => {
    if (invalid) return []
    const search = query.toLowerCase()
    return ledgers[kind].filter((r) => {
      const at = Date.parse(r.at)
      return at >= dateBounds.start && at < dateBounds.end &&
        `${r.id} ${r.user.name} ${r.user.email} ${r.user.id} ${r.invitee?.name} ${r.invitee?.email} ${r.invitee?.id} ${r.code}`
          .toLowerCase()
          .includes(search)
    })
  }, [ledgers, kind, dateBounds, invalid, query])
  const identity = (p: Person) => (
    <div className='min-w-0 space-y-1'>
      <button
        type='button'
        data-referral-person={p.id}
        onClick={(event) => onPerson(p, event.currentTarget)}
        className='block max-w-full truncate text-left text-sm font-medium underline-offset-4 hover:underline focus-visible:rounded focus-visible:outline-2'
        title={p.name}
      >
        {p.name}
      </button>
      <div className='truncate text-xs text-muted-foreground' title={p.email}>
        {p.email}
      </div>
      <div className='truncate font-mono text-[11px] text-muted-foreground' title={p.id}>#{p.id}</div>
    </div>
  )
  const columns: ColumnDef<LedgerRow>[] = []
  const add = (
    id: string,
    label: string,
    cell: (r: LedgerRow) => React.ReactNode,
    size = 140
  ) =>
    columns.push({
      id,
      accessorFn: (r) =>
        id === 'user'
          ? r.user.name
          : id === 'invitee'
            ? r.invitee?.name
            : id === 'payment'
              ? r.credited
              : id === 'status'
                ? (r.status ?? 'completed')
                : id === 'order'
                  ? r.id
                  : r[id as keyof LedgerRow],
      size,
      meta: { label },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={label} />
      ),
      cell: ({ row }) => cell(row.original),
    })
  if (kind === 'rebates')
    add(
      'order',
      tr('order'),
      (r) => <span className='block truncate font-mono text-xs' title={r.id}>{r.id}</span>,
      170
    )
  add(
    'user',
    tr(kind === 'withdrawals' ? 'user' : 'inviter'),
    (r) => identity(r.user),
    190
  )
  if (kind !== 'withdrawals')
    add('invitee', tr('invitee'), (r) => identity(r.invitee!), 190)
  if (kind === 'invitations') {
    add('code', tr('code'), (r) => (
      <span className='font-mono text-xs'>{r.code}</span>
    ))
    add('amount', tr('total'), (r) => (
      <span className='font-medium tabular-nums'>{money(r.amount)}</span>
    ))
  }
  if (kind === 'rebates') {
    add(
      'payment',
      tr('payment'),
      (r) => (
        <div className='space-y-1 text-xs tabular-nums'>
          <div>
            {tr('credited')} {money(r.credited)}
          </div>
          <div className='text-muted-foreground'>
            {tr('paid')} {money(r.paid, 'CNY')}
          </div>
        </div>
      ),
      160
    )
    add('amount', tr('rebate'), (r) => (
      <div className='space-y-1 tabular-nums'>
        <div className='font-medium'>{money(r.amount)}</div>
        <div className='text-xs text-muted-foreground'>{r.rate ?? '0'}%</div>
      </div>
    ))
    add(
      'status',
      tr('status'),
      (r) => (
        <Badge
          variant='secondary'
          className={
            r.status === 'frozen'
              ? 'bg-badge-warning font-normal text-badge-warning-foreground'
              : 'bg-badge-success font-normal text-badge-success-foreground'
          }
        >
          {r.status === 'frozen'
            ? t('personalReferrals.frozen')
            : tr('completed')}
        </Badge>
      ),
      100
    )
  }
  if (kind === 'withdrawals')
    for (const key of [
      'amount',
      'balance',
      'available',
      'frozen',
      'total',
    ] as const)
      add(
        key,
        tr(key),
        (r) => <span className='tabular-nums'>{money(r[key])}</span>,
        125
      )
  add(
    'at',
    t('referrals.time'),
    (r) => (
      <span className='text-xs text-muted-foreground tabular-nums'>
        {date(r.at)}
      </span>
    ),
    180
  )
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data,
    columns,
    state: { sorting, columnVisibility: visibility },
    onSortingChange: setSorting,
    onColumnVisibilityChange: setVisibility,
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
    getPaginationRowModel: getPaginationRowModel(),
    getRowId: (r) => r.id,
  })
  const exportRecords = () => {
    const fields = {
      invitations: ['invitee_id', 'invitee_name', 'code', 'amount_cents'],
      rebates: [
        'invitee_id',
        'invitee_name',
        'credited_cents',
        'paid_cents',
        'amount_cents',
        'rate_percent',
        'status',
      ],
      withdrawals: [
        'amount_cents',
        'balance_cents',
        'available_cents',
        'frozen_cents',
        'total_cents',
      ],
    }
    downloadCsv(`referrals-${kind}.csv`, [
      ['id', 'at', 'user_id', 'user_name', 'user_email', ...fields[kind]],
      ...table.getSortedRowModel().rows.map(({ original: r }) => [
        r.id,
        r.at,
        r.user.id,
        r.user.name,
        r.user.email,
        ...(kind === 'withdrawals'
          ? [r.amount, r.balance, r.available, r.frozen, r.total]
          : kind === 'invitations'
            ? [r.invitee?.id, r.invitee?.name, r.code, r.amount]
            : [
                r.invitee?.id,
                r.invitee?.name,
                r.credited,
                r.paid,
                r.amount,
                r.rate,
                r.status ?? 'completed',
              ]),
      ]),
    ])
  }
  const total = data.reduce((sum, entry) => sum + entry.amount, 0)
  const count = new Set(data.map((entry) => entry.user.id)).size
  const pending = loading || state.isError || invalid
  return (
    <div className='flex min-h-0 flex-1 flex-col gap-3'>
      <dl className='grid shrink-0 grid-cols-2 gap-3 sm:grid-cols-3'>
        <MetricCard label={tr(kind)} value={pending ? '—' : data.length} icon={<ListFilter />} />
        <MetricCard label={tr(kind === 'withdrawals' ? 'user' : 'inviter')} value={pending ? '—' : count} icon={<Users />} />
        <div className='col-span-2 grid sm:col-span-1'>
          <MetricCard label={kind === 'withdrawals' ? tr('amount') : t('workspaceUi.total')} value={pending ? '—' : money(total)} icon={<Coins />} iconClassName='bg-badge-success text-badge-success-foreground' />
        </div>
      </dl>
      <DataTableToolbarLayout
        actions={
          <>
            <Button
              type='button'
              size='sm'
              variant='outline'
              disabled={!data.length || invalid}
              onClick={exportRecords}
            >
              <Download className='size-4' />
              {tr('export')}
            </Button>
            <DataTableViewOptions table={table} />
          </>
        }
      >
        <Input
          className='h-8 w-full text-base sm:w-56 md:text-sm'
          aria-label={tr('search')}
          placeholder={tr('search')}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value)
            table.setPageIndex(0)
          }}
        />
        <DateFilter
          label={tr('from')}
          value={from}
          onChange={(v) => {
            setFrom(v)
            table.setPageIndex(0)
          }}
        />
        <DateFilter
          label={tr('to')}
          value={to}
          onChange={(v) => {
            setTo(v)
            table.setPageIndex(0)
          }}
        />
        {(from || to || query) && (
          <Button
            size='icon'
            className='size-8'
            variant='ghost'
            aria-label={tr('clear')}
            onClick={() => {
              setFrom('')
              setTo('')
              setQuery('')
            }}
          >
            <X className='size-4' />
          </Button>
        )}
      </DataTableToolbarLayout>
      {invalid && (
        <p role='alert' className='sr-only'>
          {tr('invalidRange')}
        </p>
      )}
      {state.isError && <QueryState error={state.error} retry={state.refetch} busy={state.isFetching} />}
      <TableViewport aria-busy={loading}>
        <DataTableRows
          table={table}
          label={tr(kind)}
          loading={loading && !invalid}
          className='table-fixed [&_td]:align-middle'
          containerClassName='hidden lg:block'
          stickyHeader
          fixedColumnWidths
          headClassName='bg-muted/50 px-3'
          cellClassName='px-3 py-2.5'
        />
        <div className='divide-y lg:hidden'>
          {loading && !invalid && <QueryState />}
          {!invalid &&
            table.getRowModel().rows.map((row) => (
              <div
                key={row.id}
                className='grid grid-cols-2 gap-x-4 gap-y-3 p-4'
              >
                {row.getVisibleCells().map((c) => (
                  <div key={c.id} className='min-w-0'>
                    <div className='mb-1 text-xs text-muted-foreground'>
                      {c.column.columnDef.meta?.label}
                    </div>
                    {flexRender(c.column.columnDef.cell, c.getContext())}
                  </div>
                ))}
              </div>
            ))}
        </div>
        {((!loading && !state.error && !data.length) || invalid) && (
          <div className='p-12 text-center text-sm text-muted-foreground'>
            {invalid ? t('referrals.invalidRange') : t('data_table.no_results')}
          </div>
        )}
      </TableViewport>
      <DataTablePagination table={table} />
    </div>
  )
}

const detailMetrics = [
  'code',
  'rate',
  'invited',
  'rewarded',
  'withdrawable',
  'historical',
] as const

export function ReferralPage({ kind }: { kind: RecordKind }) {
  const { t, i18n } = useTranslation()
  const trigger = useRef<HTMLButtonElement | null>(null)
  const heading = useRef<HTMLHeadingElement>(null)
  const [person, setPerson] = useState<Person | null>(null)
  const detail = useEngagementQuery<ManagementReferralDetail>(
    `referrals-${person?.id ?? ''}`,
    !!person
  )
  const detailLoading = detail.isPending && !detail.data
  const open = (p: Person, button: HTMLButtonElement) => {
    trigger.current = button
    setPerson(p)
  }
  const dollars = new Intl.NumberFormat(i18n.language, {
    style: 'currency',
    currency: 'USD',
    currencyDisplay: 'narrowSymbol',
  })
  const metrics = detail.data && {
    code: <span className='font-mono text-sm'>{detail.data.summary.code}</span>,
    rate: `${detail.data.rate}%`,
    invited: detail.data.summary.invited,
    rewarded: detail.data.summary.rewarded,
    withdrawable: dollars.format(Number(detail.data.summary.available)),
    historical: dollars.format(Number(detail.data.summary.total)),
  }
  return (
    <>
      <Header fixed className='bg-background' />
      <Main fixed id='content' className='min-h-0'>
        <div data-slot='page-heading' className='flex items-center gap-2'>
          <h1 ref={heading} tabIndex={-1} className='text-2xl font-semibold tracking-tight'>
            {t('sidebar.referrals')}
          </h1>
        </div>
        <nav aria-label={t('sidebar.referrals')} className='mb-3 inline-grid shrink-0 grid-cols-3 gap-1 self-start rounded-lg bg-muted p-1'>
          {(['invitations', 'rebates', 'withdrawals'] as const).map((page) => (
            <Link key={page} to={`/referrals/${page}` as const}
              aria-current={page === kind ? 'page' : undefined}
              className='rounded-md px-2 py-1.5 text-center text-xs font-medium text-muted-foreground transition-colors hover:text-foreground aria-[current=page]:bg-background aria-[current=page]:text-foreground aria-[current=page]:shadow-sm sm:px-4 sm:text-sm'>
              {t(`referrals.${page}`)}
            </Link>
          ))}
        </nav>
        <Records key={kind} kind={kind} onPerson={open} />
      </Main>
      <Dialog
        open={Boolean(person)}
        onOpenChange={(v) => {
          if (!v) setPerson(null)
        }}
      >
        <DialogContent
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            const original = trigger.current
            const target = original?.isConnected && original.getClientRects().length
              ? original
              : Array.from(
                  document.querySelectorAll<HTMLButtonElement>(
                    'main button[data-referral-person]'
                  )
                ).find(
                  (button) =>
                    button.dataset.referralPerson ===
                      original?.dataset.referralPerson &&
                    button.getClientRects().length > 0
                )
            const focusTarget = target ?? heading.current
            focusTarget?.focus()
          }}
          className='max-h-[calc(100dvh-2rem)] gap-0 overflow-y-auto p-0 sm:max-w-lg'
        >
          <DialogHeader className='border-b px-5 py-5 pr-12 text-left sm:px-6'>
            <DialogTitle>{t('referrals.detail')}</DialogTitle>
            <DialogDescription className='sr-only'>
              {t('referrals.detailDescription')}
            </DialogDescription>
          </DialogHeader>
          {person && (
            <div className='space-y-4 p-5 sm:p-6'>
              <div className='space-y-1 rounded-lg border p-4'>
                <div className='text-xs font-medium tabular-nums'>#{person.id}</div>
                <div className='text-sm font-medium wrap-anywhere'>{person.email}</div>
                <div className='text-sm text-muted-foreground wrap-anywhere'>{person.name}</div>
              </div>
              {(detailLoading || metrics) && (
                <dl className='grid grid-cols-2 gap-3' aria-busy={detailLoading}>
                  {detailMetrics.map((key) => (
                    <MetricCard
                      key={key}
                      label={t(`referrals.${key}`)}
                      value={metrics?.[key] ?? <Skeleton className='h-6 w-20 max-w-full motion-reduce:animate-none' />}
                    />
                  ))}
                </dl>
              )}
            </div>
          )}
        </DialogContent>
      </Dialog>
    </>
  )
}
