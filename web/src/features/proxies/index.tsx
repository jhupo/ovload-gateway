import { useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import {
  type ColumnDef,
  type ColumnFiltersState,
  type RowSelectionState,
  type VisibilityState,
  flexRender,
  getCoreRowModel,
  useReactTable,
} from '@tanstack/react-table'
import {
  Copy,
  MoreHorizontal,
  Pencil,
  Plus,
  Power,
  RefreshCw,
  Trash2,
  Users,
  Wifi,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { proxies, type ProxyRecord } from '@/api/proxies'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { DataTableBulkActions, DataTableToolbar } from '@/components/data-table'
import { TableViewport } from '@/components/data-table/viewport'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { ProfileDropdown } from '@/components/profile-dropdown'
import { RequestErrorToast } from '@/components/request-error-toast'
import { ProxyAccounts } from './accounts'
import {
  ProxyExit,
  ProxyLatency,
  ProxyLocationCell,
  ProxyPagination,
  ProxyStatus,
} from './components'
import { ProxyEditor } from './editor'

const route = getRouteApi('/_authenticated/proxies/')
export function Proxies() {
  const owner = useIdentitySession((s) => s.session?.id)
  return <ProxyDirectory key={owner ?? 'signed-out'} />
}
function ProxyDirectory() {
  const { t, i18n } = useTranslation()
  const owner = useIdentitySession((s) => s.session?.id)
  useIdentitySession((s) => s.grants)
  const canRead = allows('provider_accounts.read'),
    canManage = allows('provider_accounts.manage')
  const search = route.useSearch(),
    navigate = route.useNavigate(),
    client = useQueryClient()
  const [page, setPage] = useState(1),
    [pageSize, setSize] = useState(10)
  const [columnFilters, setColumnFilters] = useState<ColumnFiltersState>([])
  const [rowSelection, setRowSelection] = useState<RowSelectionState>({})
  const [editor, setEditor] = useState<{ item?: ProxyRecord } | null>(null)
  const [associated, setAssociated] = useState<ProxyRecord | null>(null)
  const [confirmation, setConfirmation] = useState<ProxyRecord[]>([])
  const trigger = useRef<HTMLElement | null>(null)
  const add = useRef<HTMLButtonElement>(null)
  const remember = (e: React.MouseEvent<HTMLElement>) => {
    trigger.current = e.currentTarget
  }
  const restoreFocus = () =>
    requestAnimationFrame(() =>
      (trigger.current?.isConnected ? trigger.current : add.current)?.focus()
    )
  const params = new URLSearchParams({
    page: String(page),
    pageSize: String(pageSize),
    search: search.query,
  })
  const protocols = columnFilters.find((f) => f.id === 'endpoint')?.value as
    | string[]
    | undefined
  const statuses = columnFilters.find((f) => f.id === 'enabled')?.value as
    | string[]
    | undefined
  if (protocols?.length) params.set('protocols', protocols.join(','))
  if (statuses?.length === 1)
    params.set('enabled', String(statuses[0] === 'enabled'))
  const directory = useQuery({
    queryKey: ['proxies', owner, params.toString()],
    queryFn: ({ signal }) => proxies.list(params, signal),
    enabled: !!owner && canRead,
    retry: false,
  })
  const items = directory.data?.items ?? []
  const refresh = () => {
    for (const key of [
      'proxies',
      'proxy-accounts',
      'proxy-assign-accounts',
      'upstream-accounts',
      'account-proxy-options',
    ])
      void client.invalidateQueries({ queryKey: [key, owner] })
  }
  const mutation = useMutation({
    mutationFn: async ({
      records,
      action,
    }: {
      records: ProxyRecord[]
      action: 'delete' | 'toggle' | 'test'
    }) => {
      let failed = 0
      for (const record of records) {
        if (useIdentitySession.getState().session?.id !== owner)
          throw new Error(t('liveInfrastructure.sessionChanged'))
        if (action === 'delete') await proxies.delete(record)
        else if (action === 'toggle')
          await proxies.update(record, {
            name: record.name,
            enabled: !record.enabled,
          })
        else {
          const [result] = await proxies.test(record, true)
          if (result?.status !== 'succeeded' || !result.data.lastTest?.success)
            failed++
        }
      }
      if (failed)
        throw new Error(t('proxyDesign.testsFailed', { count: failed }))
    },
    onSuccess: (_, command) => {
      if (useIdentitySession.getState().session?.id !== owner) return
      setConfirmation([])
      setRowSelection({})
      refresh()
      if (
        command.action === 'delete' &&
        command.records.length === items.length &&
        page > 1
      )
        setPage(page - 1)
      toast.success(
        t(
          command.action === 'test'
            ? 'liveInfrastructure.testPassed'
            : 'liveInfrastructure.saved'
        )
      )
    },
    onError: (error) => {
      if (useIdentitySession.getState().session?.id === owner) {
        setConfirmation([])
        setRowSelection({})
        refresh()
        toast.error(error.message)
      }
    },
  })
  const busy = mutation.isPending
  function changePage(next: number) {
    setRowSelection({})
    setPage(next)
  }
  const date = (value: string | null) =>
    value
      ? new Intl.DateTimeFormat(i18n.language, {
          month: '2-digit',
          day: '2-digit',
          hour: '2-digit',
          minute: '2-digit',
        }).format(new Date(value))
      : '—'
  function showAccounts(record: ProxyRecord, e: React.MouseEvent<HTMLElement>) {
    remember(e)
    setAssociated(record)
  }
  function actions(item: ProxyRecord) {
    return (
      <div className='flex items-center justify-end'>
        <DropdownMenu modal={false}>
          <DropdownMenuTrigger asChild>
            <Button
              variant='ghost'
              size='icon'
              className='size-8 text-muted-foreground shadow-none hover:text-foreground data-[state=open]:bg-muted data-[state=open]:text-foreground'
              aria-label={t('proxies.actionsFor', { name: item.name })}
              onClick={remember}
            >
              <MoreHorizontal className='size-4' aria-hidden='true' />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align='end' className='w-40'>
            <DropdownMenuItem
              disabled={!canManage || busy}
              onSelect={() =>
                mutation.mutate({ records: [item], action: 'test' })
              }
            >
              <Wifi />
              {t('proxies.test')}
            </DropdownMenuItem>
            <DropdownMenuItem
              disabled={!canManage || busy}
              onSelect={() => setEditor({ item })}
            >
              <Pencil />
              {t('proxies.edit')}
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => setAssociated(item)}>
              <Users />
              {t('proxies.accounts')}
            </DropdownMenuItem>
            <DropdownMenuItem
              disabled={!canManage || busy}
              onSelect={() =>
                mutation.mutate({ records: [item], action: 'toggle' })
              }
            >
              <Power />
              {t(`liveInfrastructure.${item.enabled ? 'disable' : 'enable'}`)}
            </DropdownMenuItem>
            <DropdownMenuItem
              onSelect={async () => {
                try {
                  await navigator.clipboard.writeText(item.endpoint)
                  toast.success(t('proxies.copied'))
                } catch {
                  toast.error(t('proxies.copyFailed'))
                }
              }}
            >
              <Copy />
              {t('proxyDesign.copyAddress')}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              variant='destructive'
              disabled={!canManage || busy}
              onSelect={() => setConfirmation([item])}
            >
              <Trash2 />
              {t('proxies.delete')}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    )
  }
  const [columnVisibility, setColumnVisibility] = useState<VisibilityState>({})
  const columns: ColumnDef<ProxyRecord>[] = [
    {
      id: 'select',
      enableHiding: false,
      header: ({ table: tInstance }) => (
        <Checkbox
          aria-label={t('proxies.selectPage')}
          disabled={!items.length || busy}
          checked={
            tInstance.getIsAllPageRowsSelected() ||
            (tInstance.getIsSomePageRowsSelected() && 'indeterminate')
          }
          onCheckedChange={(checked) =>
            tInstance.toggleAllPageRowsSelected(!!checked)
          }
        />
      ),
      cell: ({ row }) => (
        <Checkbox
          aria-label={t('proxies.selectRow', { name: row.original.name })}
          disabled={busy}
          checked={row.getIsSelected()}
          onCheckedChange={(checked) => row.toggleSelected(!!checked)}
        />
      ),
    },
    {
      accessorKey: 'name',
      header: t('proxyDesign.name'),
      cell: ({ row }) => (
        <div className='max-w-56 min-w-32 py-3 font-medium break-words whitespace-normal'>
          {row.original.name}
        </div>
      ),
    },
    {
      accessorKey: 'endpoint',
      header: t('proxyDesign.address'),
      cell: ({ row }) => (
        <span
          title={row.original.endpoint}
          className='block max-w-56 truncate font-mono text-xs text-muted-foreground'
        >
          {row.original.endpoint}
        </span>
      ),
    },
    {
      accessorKey: 'enabled',
      header: t('proxyDesign.status'),
      cell: ({ row }) => <ProxyStatus enabled={row.original.enabled} />,
    },
    {
      id: 'exitIp',
      accessorFn: (r) => r.lastTest?.exitIp,
      header: t('proxyDesign.exitIp'),
      cell: ({ row }) => <ProxyExit record={row.original} />,
    },
    {
      id: 'region',
      accessorFn: (r) => r.detectedLocation?.location.city ?? r.location?.city,
      header: t('proxyDesign.region'),
      cell: ({ row }) => <ProxyLocationCell record={row.original} />,
    },
    {
      id: 'latency',
      accessorFn: (r) => r.lastTest?.latencyMs,
      header: t('proxyDesign.latency'),
      cell: ({ row }) => <ProxyLatency record={row.original} />,
    },
    {
      accessorKey: 'accountCount',
      header: t('proxyDesign.accounts'),
      cell: ({ row }) => (
        <Button
          variant='ghost'
          size='sm'
          aria-label={t('proxyDesign.accountsFor', { name: row.original.name })}
          onClick={(e) => showAccounts(row.original, e)}
        >
          <Users />
          {row.original.accountCount}
        </Button>
      ),
    },
    {
      accessorKey: 'lastTestAt',
      header: t('proxyDesign.testedAt'),
      cell: ({ row }) => (
        <span className='text-xs text-muted-foreground tabular-nums'>
          {date(row.original.lastTestAt)}
        </span>
      ),
    },
    {
      id: 'actions',
      header: () => <span className='sr-only'>{t('proxyDesign.actions')}</span>,
      enableHiding: false,
      cell: ({ row }) => actions(row.original),
    },
  ]
  // Server search and pagination stay authoritative; the shared table controls column visibility.
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: items,
    columns,
    getRowId: (item) => item.id,
    enableRowSelection: true,
    onRowSelectionChange: setRowSelection,
    state: {
      rowSelection,
      columnVisibility,
      globalFilter: search.query,
      columnFilters,
    },
    onColumnVisibilityChange: setColumnVisibility,
    onColumnFiltersChange: (update) => {
      setColumnFilters(update)
      changePage(1)
    },
    onGlobalFilterChange: (update) => {
      const query = typeof update === 'function' ? update(search.query) : update
      changePage(1)
      void navigate({ search: (old) => ({ ...old, query }), replace: true })
    },
    manualFiltering: true,
    manualPagination: true,
    getCoreRowModel: getCoreRowModel(),
  })
  const selectedRecords = table
    .getSelectedRowModel()
    .rows.map((row) => row.original)
  return (
    <>
      <Header fixed className='bg-background'>
        <ProfileDropdown />
      </Header>
      <Main fixed id='content' className='min-h-0'>
        <div
          data-slot='page-heading'
          className='flex shrink-0 flex-wrap items-center justify-between gap-2'
        >
          {/* ai-design-check-ignore-next-line use-shared-looks -- Match the existing Main page-heading convention; the project has no Heading component. */}
          <h1 className='text-2xl font-semibold'>{t('proxies.title')}</h1>

          <div className='flex items-center gap-2'>
            <Button
              variant='ghost'
              size='icon'
              aria-label={t('proxies.refresh')}
              disabled={directory.isFetching}
              onClick={refresh}
            >
              <RefreshCw />
            </Button>
            <Button
              ref={add}
              disabled={!owner || !canManage}
              onClick={(e) => {
                remember(e)
                setEditor({})
              }}
            >
              <Plus />
              {t('proxies.add')}
            </Button>
          </div>
        </div>
        <DataTableToolbar
          table={table}
          searchPlaceholder={t('proxies.search')}
          filters={[
            {
              columnId: 'endpoint',
              title: t('proxies.protocol'),
              options: ['http', 'https', 'socks5', 'socks5h'].map((value) => ({
                value,
                label: value.toUpperCase(),
              })),
            },
            {
              columnId: 'enabled',
              title: t('proxyDesign.status'),
              options: [
                { value: 'enabled', label: t('liveInfrastructure.enabled') },
                { value: 'disabled', label: t('liveInfrastructure.disabled') },
              ],
            },
          ]}
        />
        {directory.error && (
          <RequestErrorToast message={directory.error.message} />
        )}
        <TableViewport>
          <div className='hidden md:block'>
            <Table>
              <TableHeader className='sticky top-0 z-20 bg-card'>
                {table.getHeaderGroups().map((group) => (
                  <TableRow key={group.id}>
                    {group.headers.map((header) => (
                      <TableHead
                        key={header.id}
                        className={
                          header.id === 'select'
                            ? 'w-10 ps-4'
                            : header.id === 'actions'
                              ? 'sticky right-0 z-20 w-12 border-l bg-card pe-2 text-end'
                              : undefined
                        }
                      >
                        {header.isPlaceholder
                          ? null
                          : flexRender(
                              header.column.columnDef.header,
                              header.getContext()
                            )}
                      </TableHead>
                    ))}
                  </TableRow>
                ))}
              </TableHeader>
              <TableBody>
                {table.getRowModel().rows.map((row) => (
                  <TableRow
                    key={row.id}
                    className='group/row'
                    data-state={row.getIsSelected() ? 'selected' : undefined}
                  >
                    {row.getVisibleCells().map((cell) => (
                      <TableCell
                        key={cell.id}
                        className={
                          cell.column.id === 'select'
                            ? 'ps-4'
                            : cell.column.id === 'actions'
                              ? 'sticky right-0 z-10 w-12 border-l bg-card pe-2 text-end transition-colors group-hover/row:bg-muted'
                              : undefined
                        }
                      >
                        {flexRender(
                          cell.column.columnDef.cell,
                          cell.getContext()
                        )}
                      </TableCell>
                    ))}
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
          <div className='divide-y md:hidden'>
            {table.getRowModel().rows.map((row) => {
              const item = row.original
              return (
                <article
                  key={item.id}
                  data-state={row.getIsSelected() ? 'selected' : undefined}
                  className='space-y-3 p-4 data-[state=selected]:bg-muted/50'
                >
                  <div className='flex items-start gap-2.5'>
                    <Checkbox
                      className='mt-0.5'
                      aria-label={t('proxies.selectRow', { name: item.name })}
                      disabled={busy}
                      checked={row.getIsSelected()}
                      onCheckedChange={(checked) =>
                        row.toggleSelected(!!checked)
                      }
                    />
                    <div className='min-w-0 flex-1 space-y-1'>
                      <div className='text-sm font-medium break-words'>
                        {item.name}
                      </div>
                      <div className='font-mono text-xs break-all text-muted-foreground'>
                        {item.endpoint}
                      </div>
                    </div>
                    <ProxyStatus enabled={item.enabled} />
                  </div>
                  <div className='grid grid-cols-2 gap-3 rounded-md bg-muted/30 px-3 py-2 text-xs'>
                    <ProxyLocationCell record={item} />
                    <div className='space-y-0.5 text-end'>
                      <ProxyLatency record={item} />
                      <div className='text-muted-foreground tabular-nums'>
                        {date(item.lastTestAt)}
                      </div>
                    </div>
                  </div>
                  <ProxyExit record={item} />
                  <div className='flex items-center justify-between border-t pt-2'>
                    <Button
                      variant='ghost'
                      size='sm'
                      onClick={(e) => showAccounts(item, e)}
                    >
                      <Users />
                      {t('proxies.accountCount', { count: item.accountCount })}
                    </Button>
                    {actions(item)}
                  </div>
                </article>
              )
            })}
          </div>
          {!items.length && (
            <p className='p-12 text-center text-sm text-muted-foreground'>
              {!canRead
                ? t('liveInfrastructure.permissionRequired')
                : directory.isPending
                  ? t('liveInfrastructure.loading')
                  : directory.isError
                    ? '—'
                    : t('proxies.empty')}
            </p>
          )}
        </TableViewport>
        <DataTableBulkActions table={table} entityName={t('proxies.title')}>
          <Button
            size='sm'
            variant='outline'
            className='h-8'
            disabled={busy || !canManage}
            onClick={() =>
              mutation.mutate({ records: selectedRecords, action: 'test' })
            }
          >
            <Wifi className='size-3.5' />
            {t('proxies.test')}
          </Button>
          <Button
            size='sm'
            variant='destructive'
            className='h-8'
            disabled={busy || !canManage}
            onClick={() => setConfirmation(selectedRecords)}
          >
            <Trash2 className='size-3.5' />
            {t('proxies.delete')}
          </Button>
        </DataTableBulkActions>
        <ProxyPagination
          page={page}
          pageSize={pageSize}
          total={directory.data?.page.total ?? 0}
          busy={directory.isFetching || busy}
          onPage={changePage}
          onSize={(size) => {
            setSize(size)
            changePage(1)
          }}
        />
        {editor && owner && (
          <ProxyEditor
            item={editor.item}
            owner={owner}
            onClose={() => setEditor(null)}
            onSaved={refresh}
            restoreFocus={restoreFocus}
          />
        )}
        {associated && owner && (
          <ProxyAccounts
            record={associated}
            owner={owner}
            canManage={canManage}
            onClose={() => setAssociated(null)}
            onChanged={refresh}
            restoreFocus={restoreFocus}
          />
        )}
        <ConfirmDialog
          open={confirmation.length > 0}
          onOpenChange={(open) => {
            if (!open && !busy) setConfirmation([])
          }}
          title={t('proxies.deleteTitle', { count: confirmation.length })}
          desc={confirmation.map((item) => item.name).join('、')}
          confirmText={t('proxies.delete')}
          destructive
          isLoading={busy}
          handleConfirm={() =>
            mutation.mutate({ records: confirmation, action: 'delete' })
          }
        />
      </Main>
    </>
  )
}
