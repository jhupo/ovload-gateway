import { useState } from 'react'
import { type ColumnDef } from '@tanstack/react-table'
import { Gift } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { ApiError } from '@/api/errors'
import { useCommerceCommand } from '@/hooks/use-commerce'
import { useCommercePage } from '@/hooks/use-commerce-page'
import { useRecordFormat } from '@/hooks/use-record-format'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { FieldError } from '@/components/field-layout'
import { DataTableColumnHeader, DataTableFrame } from '@/components/data-table'
import type { ServerFilters } from '@/components/data-table/server-state'
import { QueryState } from '@/components/query-state'
import { RecordSummary } from '@/components/record-summary'
import { ContentSection } from '@/components/layout/content-section'
import { type PersonalRedemption } from './data'

export function UserRedeem() {
  const { t } = useTranslation()
  const tr = (key: string) => t(`personalRedeem.${key}`)
  const format = useRecordFormat()
  const timeLabel = t('personalRedeem.time')
  const [tableFilters, setTableFilters] = useState<ServerFilters>({
    search: '',
    columns: [],
  })
  const filter = (id: string) =>
    (
      tableFilters.columns.find((c) => c.id === id)?.value as
        | string[]
        | undefined
    )
      ?.map((v) => (id === 'type' && v === 'plan' ? 'subscription' : v))
      .join(',') ?? 'all'
  const { redemptions, fetching, ready, error, refresh, tableState } =
    useCommercePage('redemptions', {
      search: tableFilters.search,
      status: filter('status'),
      type: filter('type'),
    })
  const { execute, busy: redeeming } = useCommerceCommand(false)
  const busy = redeeming

  const [code, setCode] = useState('')
  const [redeemError, setRedeemError] = useState('')
  const personalRedemptions: PersonalRedemption[] = redemptions.map((r) => ({
    id: r.id,
    maskedCode: r.code.slice(0, 4) + '…' + r.code.slice(-4),
    type: r.type === 'subscription' ? 'plan' : r.type,
    creditCents: r.type === 'balance' ? r.value : null,
    plan:
      r.type === 'concurrency'
        ? '+' + r.value + ' ' + t('redemption.concurrency')
        : r.planName,
    redeemedAt: r.at,
  }))
  const columns: ColumnDef<PersonalRedemption>[] = [
    {
      accessorKey: 'maskedCode',
      enableHiding: false,
      header: tr('code'),
      cell: ({ row }) => (
        <span className='font-mono text-xs'>{row.original.maskedCode}</span>
      ),
    },
    {
      accessorKey: 'type',
      meta: { label: tr('type') },
      header: tr('type'),
      filterFn: (row, id, values: string[]) =>
        values.includes(row.getValue(id)),
      cell: ({ row }) => (
        <Badge variant='secondary' className='font-normal'>
          {tr(row.original.type)}
        </Badge>
      ),
    },
    {
      id: 'benefit',
      accessorFn: (record) => record.plan ?? String(record.creditCents),
      meta: { label: tr('benefit') },
      header: tr('benefit'),
      cell: ({ row }) =>
        row.original.creditCents !== null ? (
          <span className='font-medium tabular-nums'>
            +{format.money(row.original.creditCents)}
          </span>
        ) : (
          <span className='font-medium'>{row.original.plan}</span>
        ),
    },
    {
      accessorKey: 'redeemedAt',
      meta: { label: timeLabel },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={timeLabel} />
      ),
      cell: ({ row }) => (
        <time
          dateTime={row.original.redeemedAt}
          className='text-xs text-muted-foreground tabular-nums'
        >
          {format.date(row.original.redeemedAt)}
        </time>
      ),
    },
  ]
  const warning = error && <QueryState error={error} retry={refresh} busy={fetching} />
  return (
    <ContentSection title={t('userWorkspace.redeem')} fill>
      <div className='flex min-h-0 flex-1 flex-col gap-6'>
        <form
          className='max-w-xl flex-none space-y-3'
          onSubmit={(event) => {
            event.preventDefault()
            if (!code.trim() || busy) return
            setRedeemError('')
            void execute({ action: 'redeem', code: code.trim() })
              .then(() => {
                setCode('')
                toast.success(t('commerce.redeemed'))
              })
              .catch((error: unknown) => {
                const message = error instanceof ApiError ? error.message : t('errors.something_went_wrong')
                setRedeemError(message)
                toast.error(message, { id: 'redemption-error' })
              })
          }}
        >
          <Label htmlFor='personal-redemption-code'>{tr('code')}</Label>
          <div className='flex flex-wrap items-center gap-3'>
            <Input
              id='personal-redemption-code'
              disabled={busy}
              value={code}
              onChange={(event) => {
                setCode(event.target.value)
                setRedeemError('')
              }}
              maxLength={128}
              autoComplete='off'
              spellCheck={false}
              aria-invalid={!!redeemError || undefined}
              aria-describedby={redeemError ? 'personal-redemption-error' : undefined}
              placeholder={tr('placeholder')}
              className='min-w-0 flex-1 basis-56 font-mono'
            />
            <Button type='submit' disabled={busy || !code.trim()}>
              <Gift className='size-4' />
              {tr('submit')}
            </Button>
          </div>
          {redeemError && (
            <FieldError id='personal-redemption-error'>{redeemError}</FieldError>
          )}
        </form>
        <section
          className='flex min-h-0 min-w-0 flex-1 flex-col gap-4'
          aria-labelledby='personal-redemption-history'
        >
          <h4
            id='personal-redemption-history'
            className='flex-none text-base font-semibold'
          >
            {tr('history')}
          </h4>
          {ready && warning}
          <DataTableFrame
            className='min-h-0 flex-1'
            source={{ kind: 'page', page: tableState, onFilterChange: setTableFilters, filterState: tableFilters }}
            data={personalRedemptions}
            columns={columns}
            loading={!ready && !error}
            error={!ready && warning}
            mobile={(record) => (
              <RecordSummary
                title={<code>{record.maskedCode}</code>}
                description={
                  <>
                    {record.creditCents === null ? record.plan : `+${format.money(record.creditCents)}`}
                    {' · '}
                    <time dateTime={record.redeemedAt}>{format.date(record.redeemedAt)}</time>
                  </>
                }
                status={<Badge variant='secondary'>{tr(record.type)}</Badge>}
              />
            )}
            label={tr('history')}
            searchPlaceholder={tr('search')}

            initialSorting={[{ id: 'redeemedAt', desc: true }]}
            facetedFilters={[
              {
                columnId: 'type',
                title: tr('type'),
                options: ['balance', 'plan'].map((value) => ({
                  value,
                  label: tr(value),
                })),
              },
            ]}
          />
        </section>
      </div>
    </ContentSection>
  )
}
