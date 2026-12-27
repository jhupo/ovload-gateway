import type { ReactNode } from 'react'
import type { ColumnDef } from '@tanstack/react-table'
import { useTranslation } from 'react-i18next'
import type { ListedModelKey, ModelKey, ModelKeyGroup } from '@/api/model-keys'
import { accountProviderLabel } from '@/lib/upstream-platforms'
import { formatUsd } from '@/lib/usd'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { Badge } from '@/components/ui/badge'
import { DataTableColumnHeader, DataTableFrame } from '@/components/data-table'
import type { ServerFilters, ServerTableState } from '@/components/data-table/server-state'
import { RecordFields, RecordSummary } from '@/components/record-summary'
import { UpstreamPlatformIcon } from '@/components/upstream-platform-icon'

export function ApiKeyTable({
  copyKey,
  tableState,
  filters,
  onFilterChange,
  data,
  groups,
  loading,
  error,
  now,
  actions,
}: {
  copyKey: (record: ModelKey) => ReactNode
  tableState: ServerTableState
  filters: ServerFilters
  onFilterChange: (filters: ServerFilters) => void
  data: ListedModelKey[]
  groups: ModelKeyGroup[]
  loading: boolean
  error?: ReactNode
  now: number
  actions: (record: ListedModelKey, mobile: boolean) => ReactNode
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`liveKeys.${key}`)
  const timeZone = useSiteTimezone()
  const localDate = new Intl.DateTimeFormat(i18n.language, { dateStyle: 'medium', timeZone })
  const localTime = new Intl.DateTimeFormat(i18n.language, {
    dateStyle: 'medium', timeStyle: 'short', timeZone,
  })
  const multiplier = new Intl.NumberFormat(i18n.language, {
    minimumFractionDigits: 1,
    maximumFractionDigits: 4,
  })
  const date = (value: string | null) =>
    value ? localDate.format(new Date(value)) : tr('never')
  const status = (record: ModelKey) =>
    !record.enabled
      ? 'disabled'
      : record.expires_at && Date.parse(record.expires_at) <= now
        ? 'expired'
        : 'active'
  const statusBadge = (record: ModelKey) => {
    const state = status(record)
    const variant = {
      active: 'success',
      disabled: 'neutral',
      expired: 'destructive',
    } as const
    return (
      <Badge variant={variant[state]}>
        <span className='size-1.5 rounded-full bg-current' aria-hidden='true' />
        {tr(state)}
      </Badge>
    )
  }
  const keyPrefix = (record: ModelKey) => (
    <span className='inline-flex max-w-full items-center gap-1'>
      <code className='block min-w-0 truncate font-mono text-xs' title={record.prefix}>
      {record.prefix}<span className='text-[9px] tracking-tight text-muted-foreground' aria-hidden='true'>••••••</span>
      </code>
      {copyKey(record)}
    </span>
  )
  const groupBadge = (record: ListedModelKey) => (
    <Badge variant='outline' className='max-w-full font-normal'>
      <UpstreamPlatformIcon
        provider={record.group_platform}
        label={record.group_platform ? accountProviderLabel(record.group_platform) : tr('allPlatforms')}
        className='text-muted-foreground'
      />
      <span className='min-w-0 truncate' title={record.group_name ?? record.group_id}>
        {record.group_name ?? record.group_id}
      </span>
      {record.retail_multiplier_bps !== null && (
        <span className='shrink-0 tabular-nums'>
          · {multiplier.format(record.retail_multiplier_bps / 10_000)}×
        </span>
      )}
    </Badge>
  )
  const billingBadge = (record: ModelKey) => (
    <div className='flex min-w-0 flex-wrap items-center gap-1.5'>
      <Badge variant={record.billing_source === 'subscription' ? 'info' : 'neutral'}>
        {tr(record.billing_source)}
      </Badge>
      {record.billing_source === 'subscription' && record.subscription_name && (
        <span className='max-w-40 truncate text-xs text-muted-foreground' title={record.subscription_name}>
          {record.subscription_name}
        </span>
      )}
    </div>
  )
  const todayCost = (record: ListedModelKey) => t('liveKeys.todayCost', { amount: formatUsd(record.today_usd, i18n.language) })
  const lifetimeCost = (record: ListedModelKey) => t('liveKeys.lifetimeCost', { amount: formatUsd(record.lifetime_usd, i18n.language) })
  const usage = (record: ListedModelKey) => (
    <div className='text-xs whitespace-nowrap tabular-nums'>
      <p className='font-medium'>{todayCost(record)}</p>
      <p className='text-muted-foreground'>{lifetimeCost(record)}</p>
    </div>
  )
  const expiresLabel = tr('expiration')
  const columns: ColumnDef<ListedModelKey>[] = [
    {
      accessorKey: 'name',
      enableHiding: false,
      meta: { label: tr('name'), thClassName: 'min-w-28 @5xl/keys:min-w-36' },
      header: ({ column }) => <DataTableColumnHeader column={column} title={tr('name')} />,
      cell: ({ row }) => (
        <div className='w-0 min-w-full'>
          <p className='truncate font-semibold' title={row.original.name}>{row.original.name}</p>
          {row.original.label && (
            <p className='truncate text-xs text-muted-foreground' title={row.original.label}>
              {row.original.label}
            </p>
          )}
        </div>
      ),
    },
    {
      accessorKey: 'prefix',
      header: tr('keyColumn'),
      enableSorting: false,
      meta: { className: 'w-px px-3' },
      cell: ({ row }) => keyPrefix(row.original),
    },
    {
      id: 'group',
      accessorKey: 'group_id',
      header: tr('group'),
      enableSorting: false,
      meta: { className: 'px-3', thClassName: 'min-w-40 @5xl/keys:min-w-44' },
      cell: ({ row }) => <div className='w-0 min-w-full'>{groupBadge(row.original)}</div>,
    },
    {
      id: 'billing',
      accessorKey: 'billing_source',
      header: tr('billing'),
      enableSorting: false,
      meta: { className: 'w-px px-2' },
      cell: ({ row }) => billingBadge(row.original),
    },
    {
      id: 'concurrency',
      accessorFn: (record) => record.limits.max_concurrency,
      meta: { label: tr('concurrency'), className: 'w-px px-2', tdClassName: 'text-end tabular-nums' },
      header: ({ column }) => (
        <DataTableColumnHeader
          column={column}
          title={tr('concurrencyColumn')}
          className='justify-end [&_button>svg]:ms-0'
        />
      ),
    },
    {
      id: 'rpm',
      accessorFn: (record) => record.limits.requests_per_minute,
      header: tr('rpm'),
      enableSorting: false,
      meta: { className: 'w-px', thClassName: 'text-end', tdClassName: 'text-end tabular-nums' },
    },
    {
      id: 'usage',
      accessorKey: 'lifetime_usd',
      enableSorting: false,
      header: tr('usage'),
      meta: { className: 'w-px px-2' },
      cell: ({ row }) => usage(row.original),
    },
    {
      accessorKey: 'expires_at',
      meta: { label: expiresLabel, className: 'w-px whitespace-nowrap px-2', tdClassName: 'tabular-nums' },
      header: ({ column }) => <DataTableColumnHeader column={column} title={expiresLabel} />,
      cell: ({ row }) => {
        const value = row.original.expires_at
        return value ? (
          <time dateTime={value} title={localTime.format(new Date(value))}>
            {date(value)}
          </time>
        ) : tr('never')
      },
    },
    {
      id: 'status',
      accessorFn: status,
      meta: { label: tr('status'), className: 'w-px px-2' },
      header: ({ column }) => <DataTableColumnHeader column={column} title={tr('status')} />,
      cell: ({ row }) => statusBadge(row.original),
    },
    {
      id: 'actions',
      meta: { rowActions: true },
      enableHiding: false,
      enableSorting: false,
      header: () => <span className='sr-only'>{t('common.actions')}</span>,
      cell: ({ row }) => actions(row.original, false),
    },
  ]
  return (
    <DataTableFrame
      columnSizing='content'
      viewportClassName='@container/keys @max-5xl/content:[&_td]:px-2 @max-5xl/content:[&_th]:px-2'
      initialVisibility={{ rpm: false }}
      collapseBelow={{ expires_at: 1120, billing: 980, usage: 880, concurrency: 790 }}
      source={{ kind: 'page', page: tableState, filterState: filters, onFilterChange }}
      data={data}
      loading={loading}
      error={error}
      mobile={(record) => (
        <>
          <RecordSummary
            title={record.name}
            description={<>{record.label && <p>{record.label}</p>}{keyPrefix(record)}</>}
            status={statusBadge(record)}
            action={actions(record, true)}
          />
          <RecordFields fields={[
            [tr('group'), groupBadge(record)],
            [tr('billing'), billingBadge(record)],
            [tr('concurrency'), record.limits.max_concurrency],
            [tr('rpm'), record.limits.requests_per_minute],
            [tr('expiration'), record.expires_at ? localTime.format(new Date(record.expires_at)) : tr('never')],
            [tr('usage'), usage(record)],
          ]} />
        </>
      )}
      columns={columns}
      label={tr('title')}
      searchPlaceholder={tr('search')}
      facetedFilters={[
        {
          columnId: 'group',
          title: tr('group'),
          disabled: !groups.length,
          options: groups.map(({ id, name }) => ({ value: id, label: name })),
        },
        {
          columnId: 'status',
          title: tr('status'),
          options: ['active', 'disabled', 'expired'].map(
            (value) => ({ value, label: tr(value) })
          ),
        },
        {
          columnId: 'billing',
          title: tr('billing'),
          selectionMode: 'single',
          options: ['wallet', 'subscription'].map((value) => ({ value, label: tr(value) })),
        },
      ]}
    />
  )
}
