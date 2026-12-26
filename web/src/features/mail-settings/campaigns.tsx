import { useState } from 'react'
import { type ColumnDef } from '@tanstack/react-table'
import {
  Copy,
  Ellipsis,
  Eye,
  Plus,
  RefreshCw,
  RotateCcw,
  X,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { useEngagementCommand } from '@/hooks/use-engagement'
import { useRecordFormat } from '@/hooks/use-record-format'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Label } from '@/components/ui/label'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { DataTableFrame } from '@/components/data-table'
import { DataTablePaginationControls } from '@/components/data-table/pagination'
import type { ServerFilters } from '@/components/data-table/server-state'
import {
  mailRequest,
  useMailQuery,
  type Campaign,
  type Detail,
  type MailDraft,
  type Page,
} from './campaign-api'
import { QueryState } from '@/components/query-state'
import { CampaignEditor } from './campaign-editor'

function CampaignDetails({ id, close }: { id: string; close: () => void }) {
  const { t } = useTranslation()
  const [page, setPage] = useState(0)
  const [pageSize, setPageSize] = useState(20)
  const [failed, setFailed] = useState(false)
  const result = useMailQuery<Detail>(
    { action: 'detail', id, limit: pageSize, offset: page * pageSize, failed_only: failed },
    true,
    5000
  )
  const data = result.data
  const pageCount = data ? Math.max(1, Math.ceil(data.total / pageSize)) : page + 1
  if (page >= pageCount) setPage(pageCount - 1)
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) close()
      }}
    >
      <DialogContent fixedHeight className='sm:max-w-xl'>
        <DialogHeader className='text-start'>
          <DialogTitle className='pe-5 break-words'>
            {data?.subject ?? t('campaign.detail')}
          </DialogTitle>
          <DialogDescription className='sr-only'>
            {t('campaign.detail')}
          </DialogDescription>
        </DialogHeader>
        <div className='min-h-0 flex-1 space-y-4 overflow-y-auto text-sm'>
          {(result.isPending || result.error) && (
            <QueryState error={result.error} retry={result.refetch} busy={result.isFetching} />
          )}
          <div className='break-words whitespace-pre-wrap'>{data?.body}</div>
          <Label className='flex gap-2'>
            <Checkbox
              checked={failed}
              onCheckedChange={(v) => {
                setFailed(v === true)
                setPage(0)
              }}
            />
            {t('campaign.failedOnly')}
          </Label>
          <ul className='divide-y'>
            {data?.items.map((row) => (
              <li
                key={row.id}
                className='flex flex-wrap items-center justify-between gap-x-3 py-3'
              >
                <span className='break-all'>{row.email}</span>
                <span className='text-xs text-muted-foreground'>
                  {t(`campaign.${row.status}`)} ·{' '}
                  {t('campaign.attempts', { count: row.attempts })}
                </span>
                {row.failure && (
                  <span className='basis-full text-xs text-muted-foreground'>
                    {t(`campaign.${row.failure}`)}
                  </span>
                )}
              </li>
            ))}
          </ul>
          {data?.total === 0 && (
            <p className='text-muted-foreground'>{t('common.no_data')}</p>
          )}
        </div>
        <DataTablePaginationControls
          pageIndex={page}
          pageSize={pageSize}
          pageCount={pageCount}
          onPageChange={setPage}
          onPageSizeChange={(size) => {
            setPageSize(size)
            setPage(0)
          }}
          disabled={result.isPending}
        />
      </DialogContent>
    </Dialog>
  )
}

export function Campaigns() {
  const { t } = useTranslation()
  const { date } = useRecordFormat()
  const [pagination, setPagination] = useState({ pageIndex: 0, pageSize: 10 })
  const [filters, setFilters] = useState<ServerFilters>({
    search: '',
    columns: [],
  })
  const [editor, setEditor] = useState<{ draft?: MailDraft } | null>(null)
  const [detail, setDetail] = useState<string>()
  const [confirmation, setConfirmation] = useState<{
    row: Campaign
    action: 'retry' | 'cancel'
  }>()
  const { execute, busy } = useEngagementCommand((session) => [
    ['mail-campaigns', session.id],
  ])
  const query = useMailQuery<Page<Campaign>>(
    {
      action: 'list',
      search: filters.search,
      statuses: filters.columns.find((f) => f.id === 'status')?.value ?? [],
      offset: pagination.pageIndex * pagination.pageSize,
      limit: pagination.pageSize,
    },
    true,
    5000
  )
  async function copy(id: string) {
    try {
      const draft = await mailRequest<Detail>({
        action: 'detail',
        id,
        offset: 0,
        limit: 1,
        failed_only: false,
      })
      setEditor({ draft })
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    }
  }
  function menu(row: Campaign) {
    return (
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <Button
            variant='ghost'
            size='icon-sm'
            aria-label={t('users.actions_for', { name: row.subject })}
          >
            <Ellipsis />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align='end'>
          <DropdownMenuItem onSelect={() => setDetail(row.id)}>
            <Eye />
            {t('campaign.detail')}
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => void copy(row.id)}>
            <Copy />
            {t('campaign.copy')}
          </DropdownMenuItem>
          {row.status === 'failed' && (
            <DropdownMenuItem
              onSelect={() => setConfirmation({ row, action: 'retry' })}
            >
              <RotateCcw />
              {t('campaign.retry')}
            </DropdownMenuItem>
          )}
          {['scheduled', 'sending'].includes(row.status) && (
            <DropdownMenuItem
              variant='destructive'
              onSelect={() => setConfirmation({ row, action: 'cancel' })}
            >
              <X />
              {t('campaign.cancel')}
            </DropdownMenuItem>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
    )
  }
  const status = (row: Campaign) => (
    <Badge variant={row.status === 'failed' ? 'destructive' : 'secondary'}>
      {t(`campaign.${row.status}`)}
    </Badge>
  )
  const columns: ColumnDef<Campaign>[] = [
    {
      accessorKey: 'subject',
      header: t('campaign.subject'),
      enableHiding: false,
      cell: ({ row }) => (
        <button
          type='button'
          className='block w-full truncate text-start font-medium hover:underline'
          onClick={() => setDetail(row.original.id)}
        >
          {row.original.subject}
        </button>
      ),
    },
    {
      accessorKey: 'scope',
      header: t('campaign.scope'),
      size: 115,
      cell: ({ row }) => t(`campaign.${row.original.scope}`),
    },
    {
      accessorKey: 'sent',
      header: t('campaign.progress'),
      size: 124,
      cell: ({ row }) => `${row.original.sent} / ${row.original.total}`,
    },
    { accessorKey: 'failed', header: t('campaign.failed'), size: 84 },
    {
      accessorKey: 'status',
      header: t('users.status'),
      size: 126,
      cell: ({ row }) => status(row.original),
    },
    {
      accessorKey: 'scheduled_at',
      header: t('campaign.time'),
      size: 182,
      cell: ({ row }) => date(row.original.scheduled_at),
    },
    {
      id: 'actions',
      header: () => <span className='sr-only'>{t('users.actions')}</span>,
      enableHiding: false,
      size: 60,
      meta: { rowActions: true },
      cell: ({ row }) => menu(row.original),
    },
  ]
  return (
    <div className='flex min-h-0 flex-1 flex-col gap-4'>
      <div className='flex items-center gap-2'>
        <h2 className='me-auto text-base font-semibold'>
          {t('campaign.records')}
        </h2>
        <Button
          variant='outline'
          size='icon-sm'
          aria-label={t('campaign.refresh')}
          disabled={query.isFetching}
          onClick={() => void query.refetch()}
        >
          <RefreshCw />
        </Button>
        <Button size='sm' onClick={() => setEditor({})}>
          <Plus />
          {t('campaign.new')}
        </Button>
      </div>
      <DataTableFrame
        label={t('campaign.records')}
        columnSizing='content'
        data={query.data?.items ?? []}
        columns={columns}
        loading={query.isPending}
        error={query.error?.message}
        viewportClassName='min-h-0 flex-1'
        searchPlaceholder={t('campaign.searchSubject')}
        facetedFilters={[
          {
            columnId: 'status',
            title: t('users.status'),
            options: [
              'scheduled',
              'sending',
              'completed',
              'failed',
              'cancelled',
            ].map((value) => ({ value, label: t(`campaign.${value}`) })),
          },
        ]}
        source={{
          kind: 'page',
          page: {
            pagination,
            onPaginationChange: setPagination,
            sorting: [],
            onSortingChange: () => {},
            total: query.data?.total ?? 0,
          },
          filterState: filters,
          onFilterChange: (next) => {
            setFilters(next)
            setPagination((old) => ({ ...old, pageIndex: 0 }))
          },
        }}
        mobile={(row) => (
          <div className='space-y-2 text-sm'>
            <div className='flex items-center justify-between gap-2'>
              <button
                type='button'
                className='min-w-0 truncate font-medium'
                onClick={() => setDetail(row.id)}
              >
                {row.subject}
              </button>
              {menu(row)}
            </div>
            <div className='flex flex-wrap items-center gap-2'>
              {status(row)}
              {t(`campaign.${row.scope}`)} · {row.sent}/{row.total} ·{' '}
              {t('campaign.failed')} {row.failed}
            </div>
            <div className='text-xs text-muted-foreground'>
              {date(row.scheduled_at)}
            </div>
          </div>
        )}
      />
      {editor && (
        <CampaignEditor
          initial={editor.draft}
          onClose={() => setEditor(null)}
        />
      )}
      {detail && (
        <CampaignDetails id={detail} close={() => setDetail(undefined)} />
      )}
      {confirmation && (
        <ConfirmDialog
          open
          onOpenChange={(open) => {
            if (!open) setConfirmation(undefined)
          }}
          title={t(`campaign.${confirmation.action}`)}
          desc={confirmation.row.subject}
          isLoading={busy}
          handleConfirm={() =>
            void execute({
              op: 'mail',
              command: { action: confirmation.action, id: confirmation.row.id },
            })
              .then(() => setConfirmation(undefined))
              .catch(() => {})
          }
        />
      )}
    </div>
  )
}
