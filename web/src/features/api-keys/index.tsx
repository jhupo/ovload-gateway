import { useRef, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import type { ColumnDef } from '@tanstack/react-table'
import {
  ChevronLeft,
  ChevronRight,
  Copy,
  Pencil,
  Plus,
  Power,
  RefreshCw,
  RotateCw,
  Trash2,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  modelKeys,
  type IssuedModelKey,
  type ModelKey,
  type ModelKeyInput,
} from '@/api/model-keys'
import { useIdentitySession } from '@/stores/identity-session'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { Input } from '@/components/ui/input'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { DataTableColumnHeader } from '@/components/data-table'
import { DataTableFrame } from '@/components/data-table/frame'
import { Main } from '@/components/layout/main'
import { RequestErrorToast } from '@/components/request-error-toast'
import { KeyEditor } from './editor'

type Command =
  | { type: 'create'; input: ModelKeyInput; group: string }
  | { type: 'edit'; record: ModelKey; input: ModelKeyInput }
  | { type: 'toggle' | 'rotate' | 'revoke'; record: ModelKey }

export function ApiKeys() {
  const sessionId = useIdentitySession((state) => state.session?.id)
  return <ApiKeysContent key={sessionId ?? 'signed-out'} />
}

import type { ServerFilters } from '@/components/data-table/server-state'

function ApiKeysContent() {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`liveKeys.${key}`)
  const session = useIdentitySession((state) => state.session)
  const owner = session?.id
  const client = useQueryClient()
  const [cursors, setCursors] = useState<(string | undefined)[]>([undefined])
  const [editor, setEditor] = useState<{ record?: ModelKey } | null>(null)
  const [confirmation, setConfirmation] = useState<{
    type: 'rotate' | 'revoke'
    record: ModelKey
  } | null>(null)
  const [issued, setIssued] = useState<{
    owner: string
    value: IssuedModelKey
  } | null>(null)
  const pendingCommand = useRef<{ signature: string; key: string } | null>(null)
  const timeZone = useSiteTimezone()
  const [filters, setFilters] = useState<ServerFilters>({ search: '', columns: [] })
  const selectedStatuses =
    (filters.columns.find((column) => column.id === 'status')?.value as
      | string[]
      | undefined) ?? []
  const statuses = selectedStatuses.length
    ? selectedStatuses.join(',')
    : 'active,disabled,expired'
  const page = cursors.length - 1
  const keys = useQuery({
    queryKey: ['model-keys', owner, cursors[page], filters.search, statuses],
    queryFn: ({ signal }) => modelKeys.list(cursors[page], signal, filters.search, statuses),
    placeholderData: keepPreviousData,
    enabled: session?.audience === 'customer',
    retry: false,
  })
  const groups = useQuery({
    queryKey: ['model-key-groups', owner],
    queryFn: ({ signal }) => modelKeys.groups(signal),
    enabled: session?.audience === 'customer',
    retry: false,
  })
  const mutation = useMutation({
    mutationFn: async (command: Command & { owner: string }) => {
      if (useIdentitySession.getState().session?.id !== command.owner)
        throw new Error(tr('sessionExpired'))
      const signature = JSON.stringify(command)
      if (pendingCommand.current?.signature !== signature)
        pendingCommand.current = { signature, key: crypto.randomUUID() }
      if (command.type === 'create')
        return modelKeys.create(
          { ...command.input, group_id: command.group },
          pendingCommand.current.key
        )
      if (command.type === 'rotate')
        return modelKeys.rotate(command.record, pendingCommand.current.key)
      if (command.type === 'revoke') return modelKeys.revoke(command.record)
      const input =
        command.type === 'edit'
          ? command.input
          : {
              name: command.record.name,
              limits: command.record.limits,
              expires_at: command.record.expires_at,
            }
      return modelKeys.update(command.record, {
        ...input,
        enabled:
          command.type === 'toggle'
            ? !command.record.enabled
            : command.record.enabled,
      })
    },
    onSuccess: (result, command) => {
      if (useIdentitySession.getState().session?.id !== command.owner) return
      pendingCommand.current = null
      setEditor(null)
      setConfirmation(null)
      if ('key' in result) {
        setIssued({ owner: command.owner, value: result })
        if (!result.secret_disclosed) toast.warning(tr('secretUnavailable'))
      }
      void client.invalidateQueries({
        queryKey: ['model-keys', command.owner],
      })
      toast.success(tr('saved'))
    },
    onError: (error, command) => {
      if (useIdentitySession.getState().session?.id === command.owner)
        {
          toast.error(error.message, { id: 'model-key-request' })
          if (command.type === 'create') void groups.refetch()
        }
    },
  })
  const sendCommand = (command: Command) => {
    if (owner) mutation.mutate({ ...command, owner })
  }
  const date = (value: string | null) =>
    value
      ? new Intl.DateTimeFormat(i18n.language, {
          dateStyle: 'short',
          timeStyle: 'short',
          timeZone,
        }).format(new Date(value))
      : tr('never')
  const status = (record: ModelKey) =>
    record.revoked_at
      ? 'revoked'
      : !record.enabled
        ? 'disabled'
        : record.expires_at && Date.parse(record.expires_at) <= Date.now()
          ? 'expired'
          : 'active'
  const columns: ColumnDef<ModelKey>[] = [
    {
      accessorKey: 'name',
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('name')} />
      ),
      cell: ({ row }) => (
        <span
          className='block max-w-48 truncate font-medium'
          title={row.original.name}
        >
          {row.original.name}
        </span>
      ),
    },
    {
      accessorKey: 'prefix',
      header: tr('key'),
      cell: ({ row }) => (
        <code className='font-mono text-xs'>{row.original.prefix}...</code>
      ),
    },
    {
      accessorKey: 'group_id',
      header: tr('group'),
      cell: ({ row }) => {
        const label =
          groups.data?.find((group) => group.id === row.original.group_id)
            ?.name ?? row.original.group_id
        return (
          <Badge variant='outline' className='font-normal'>
            {label}
          </Badge>
        )
      },
    },
    {
      id: 'status',
      accessorFn: status,
      header: tr('status'),
      filterFn: (row, id, values: string[]) =>
        values.includes(row.getValue(id)),
      cell: ({ row }) => {
        const state = status(row.original)
        const tone = {
          active: 'bg-badge-success text-badge-success-foreground',
          disabled: 'bg-badge-neutral text-badge-neutral-foreground',
          expired: 'bg-badge-warning text-badge-warning-foreground',
          revoked: 'bg-badge-danger text-badge-danger-foreground',
        }[state]
        return (
          <Badge
            variant='secondary'
            className={tone}
            title={
              row.original.revoked_at ? date(row.original.revoked_at) : undefined
            }
          >
            {tr(state)}
          </Badge>
        )
      },
    },
    {
      id: 'concurrency',
      accessorFn: (record) => record.limits.max_concurrency,
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('concurrency')} />
      ),
    },
    {
      id: 'rpm',
      accessorFn: (record) => record.limits.requests_per_minute,
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={tr('rpm')} />
      ),
    },
    {
      accessorKey: 'expires_at',
      header: tr('expires'),
      cell: ({ row }) => date(row.original.expires_at),
    },
    {
      id: 'actions',
      enableHiding: false,
      header: tr('actions'),
      cell: ({ row }) => {
        const record = row.original
        if (record.revoked_at) return null
        return (
          <div className='flex items-center justify-end gap-1'>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant='ghost'
                  size='icon'
                  className='size-8'
                  disabled={mutation.isPending}
                  aria-label={tr('edit')}
                  onClick={() => setEditor({ record })}
                >
                  <Pencil className='size-4' />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{tr('edit')}</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant='ghost'
                  size='icon'
                  className='size-8'
                  disabled={mutation.isPending}
                  aria-label={tr(record.enabled ? 'disable' : 'enable')}
                  onClick={() => sendCommand({ type: 'toggle', record })}
                >
                  <Power
                    className={`size-4 ${record.enabled ? 'text-muted-foreground' : 'text-emerald-500'}`}
                  />
                </Button>
              </TooltipTrigger>
              <TooltipContent>
                {tr(record.enabled ? 'disable' : 'enable')}
              </TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant='ghost'
                  size='icon'
                  className='size-8'
                  disabled={mutation.isPending}
                  aria-label={tr('rotate')}
                  onClick={() => setConfirmation({ type: 'rotate', record })}
                >
                  <RotateCw className='size-4' />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{tr('rotate')}</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant='ghost'
                  size='icon'
                  className='size-8 text-muted-foreground hover:text-destructive'
                  disabled={mutation.isPending}
                  aria-label={tr('revoke')}
                  onClick={() => setConfirmation({ type: 'revoke', record })}
                >
                  <Trash2 className='size-4' />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{tr('revoke')}</TooltipContent>
            </Tooltip>
          </div>
        )
      },
    },
  ]
  const pagination = (
    <div className='flex items-center justify-end gap-2'>
      <Button
        variant='outline'
        size='icon-sm'
        aria-label={tr('previous')}
        title={tr('previous')}
        disabled={page === 0 || keys.isFetching}
        onClick={() => setCursors((values) => values.slice(0, -1))}
      >
        <ChevronLeft className='size-4' />
      </Button>
      <span className='min-w-10 text-center text-sm tabular-nums'>
        {page + 1}
      </span>
      <Button
        variant='outline'
        size='icon-sm'
        aria-label={tr('next')}
        title={tr('next')}
        disabled={
          !keys.data?.next_cursor || keys.isFetching || cursors.length >= 1000
        }
        onClick={() =>
          setCursors((values) => [...values, keys.data!.next_cursor!])
        }
      >
        <ChevronRight className='size-4' />
      </Button>
    </div>
  )
  return (
    <Main fixed id='content' className='min-h-0'>
      <div
        data-slot='page-heading'
        className='flex flex-wrap items-center justify-between gap-3'
      >
        <h1 className='text-2xl font-bold'>{tr('title')}</h1>
        <div className='ms-auto flex shrink-0 flex-wrap items-center gap-2'>
          <Button
            variant='outline'
            size='icon-sm'
            title={tr('refresh')}
            aria-label={tr('refresh')}
            disabled={keys.isFetching}
            onClick={() => {
              void keys.refetch()
              void groups.refetch()
            }}
          >
            <RefreshCw
              className={`size-4 ${keys.isFetching ? 'animate-spin' : ''}`}
            />
          </Button>
          <Button
            size='sm'
            disabled={!groups.data?.length || groups.isError}
            onClick={() => setEditor({})}
          >
            <Plus className='size-4' />
            {tr('create')}
          </Button>
        </div>
      </div>
      {keys.isPending ? (
        <div
          role='status'
          className='py-12 text-center text-sm text-muted-foreground'
        >
          {tr('loading')}
        </div>
      ) : keys.isError ? (
        <RequestErrorToast message={keys.error.message} />
      ) : (
        <DataTableFrame
          className='min-h-0 flex-1'
          pagination={pagination}
          filterState={filters}
          onFilterChange={next => {
            setFilters(next)
            setCursors([undefined])
          }}
          data={
            selectedStatuses.includes('revoked')
              ? keys.data.items
              : keys.data.items.filter((item) => !item.revoked_at)
          }
          columns={columns}
          label={tr('title')}
          searchPlaceholder={tr('search')}
          searchText={(record) =>
            `${record.name} ${record.prefix} ${record.group_id}`
          }
          facetedFilters={[
            {
              columnId: 'status',
              title: tr('status'),
              options: ['active', 'disabled', 'expired', 'revoked'].map(
                (value) => ({ value, label: tr(value) })
              ),
            },
          ]}
        />
      )}
      {(groups.isPending || groups.isError || !groups.data?.length) && (
        <div role='status' className='flex flex-wrap items-center gap-3 rounded-md border p-4 text-sm'>
          <span>{groups.isPending ? tr('loadingGroups') : groups.isError ? tr('groupsFailed') : tr('noGroups')}</span>
          {!groups.isPending && (
            <Button variant='outline' size='sm' disabled={groups.isFetching} onClick={() => void groups.refetch()}>
              {tr('refresh')}
            </Button>
          )}
        </div>
      )}
      {editor && (
        <KeyEditor
          record={editor.record}
          groups={groups.data ?? []}
          pending={mutation.isPending}
          onClose={() => setEditor(null)}
          onSave={(input, group) =>
            sendCommand(
              editor.record
                ? { type: 'edit', record: editor.record, input }
                : { type: 'create', input, group }
            )
          }
        />
      )}
      <ConfirmDialog
        open={!!confirmation}
        onOpenChange={(open) => {
          if (!open && !mutation.isPending) setConfirmation(null)
        }}
        title={tr(confirmation?.type ?? 'revoke')}
        desc={tr(
          confirmation?.type === 'rotate' ? 'rotateWarning' : 'revokeWarning'
        )}
        confirmText={tr(confirmation?.type ?? 'revoke')}
        destructive
        isLoading={mutation.isPending}
        handleConfirm={() => {
          if (confirmation) sendCommand(confirmation)
        }}
      />
      <Dialog
        open={issued?.owner === owner && !!issued?.value.secret}
        onOpenChange={(open) => {
          if (!open) setIssued(null)
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{tr('newSecret')}</DialogTitle>
            <DialogDescription>{tr('secretWarning')}</DialogDescription>
          </DialogHeader>
          <div className='flex min-w-0 items-center gap-2'>
            <Input
              aria-label={tr('key')}
              readOnly
              value={issued?.value.secret ?? ''}
              className='min-w-0 font-mono text-xs'
            />
            <Button
              size='icon'
              variant='outline'
              className='shrink-0'
              title={tr('copy')}
              aria-label={tr('copy')}
              onClick={() => {
                if (issued?.value.secret)
                  void navigator.clipboard.writeText(issued.value.secret).then(
                    () => toast.success(tr('copied')),
                    () => toast.error(tr('copyFailed'))
                  )
              }}
            >
              <Copy className='size-4' />
            </Button>
          </div>
          <Button asChild variant='outline'><Link to='/user/developer'>{t('helpCenter.title')}</Link></Button>
        </DialogContent>
      </Dialog>
    </Main>
  )
}
