import { RequestErrorToast } from '@/components/request-error-toast'
import { type ComponentProps, useRef, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import type { PaginationState, SortingState } from '@tanstack/react-table'
import { DotsHorizontalIcon } from '@radix-ui/react-icons'
import {
  Copy,
  ExternalLink,
  Plus,
  RefreshCw,
  SquareTerminal,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  modelKeys,
  modelKeyGroupsQuery,
  type IssuedModelKey,
  type ListedModelKey,
  type ModelKey,
  type ModelKeyInput,
} from '@/api/model-keys'
import { useIdentitySession } from '@/stores/identity-session'
import { useClock } from '@/hooks/use-clock'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { Skeleton } from '@/components/ui/skeleton'
import { Button } from '@/components/ui/button'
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
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Input } from '@/components/ui/input'
import { ConfirmDialog } from '@/components/confirm-dialog'
import type { ServerFilters } from '@/components/data-table/server-state'
import { Main } from '@/components/layout/main'
import { QueryState } from '@/components/query-state'
import { ApiKeyTable } from './table'
import { KeyEditor } from './editor'
import { ccSwitchImportLink } from './cc-switch'

type KeyAction = 'toggle' | 'rotate' | 'revoke'

type Command =
  | { type: 'create'; input: ModelKeyInput; group: string }
  | { type: 'edit'; record: ModelKey; input: ModelKeyInput }
  | { type: KeyAction; record: ModelKey }

export function ApiKeys() {
  const sessionId = useIdentitySession((state) => state.session?.id)
  return <ApiKeysContent key={sessionId ?? 'signed-out'} />
}

function disclosedSecret(result: IssuedModelKey) {
  return result.secret_disclosed && !result.replayed ? result.secret : null
}

function ApiKeysContent() {
  const { t } = useTranslation()
  const tr = (key: string) => t(`liveKeys.${key}`)
  const session = useIdentitySession((state) => state.session)
  const site = useSiteIdentity()
  const owner = session?.id
  const client = useQueryClient()
  const [pagination, setPagination] = useState<PaginationState>({ pageIndex: 0, pageSize: 10 })
  const [sorting, setSorting] = useState<SortingState>([])
  const [copyTarget, setCopyTarget] = useState<ModelKey | null>(null)
  const [issued, setIssued] = useState<Record<string, string>>({})
  const [knownTotal, setKnownTotal] = useState(0)
  const [editor, setEditor] = useState<{ record?: ModelKey } | null>(null)
  const [confirmation, setConfirmation] = useState<{
    type: KeyAction
    record: ModelKey
  } | null>(null)
  const pendingCommand = useRef<{ signature: string; key: string } | null>(null)
  const main = useRef<HTMLElement>(null)
  const actionKeyId = useRef<string | null>(null)
  const now = useClock(30_000)
  const [filters, setFilters] = useState<ServerFilters>({ search: '', columns: [] })
  const params = new URLSearchParams({
    page: String(pagination.pageIndex + 1),
    size: String(pagination.pageSize),
  })
  if (filters.search.trim()) params.set('q', filters.search.trim())
  for (const filter of filters.columns) {
    if (Array.isArray(filter.value) && filter.value.length)
      params.set(filter.id, filter.value.join(','))
  }
  if (sorting[0]) {
    params.set('sort', sorting[0].id)
    params.set('desc', String(sorting[0].desc))
  }
  const keys = useQuery({
    queryKey: ['model-keys', owner, params.toString()],
    queryFn: ({ signal }) => modelKeys.list(params, signal),
    enabled: session?.audience === 'customer',
    retry: false,
  })
  if (keys.data) {
    if (keys.data.total !== knownTotal) setKnownTotal(keys.data.total)
    const pageIndex = keys.data.page - 1
    if (pageIndex !== pagination.pageIndex) setPagination({ ...pagination, pageIndex })
  }
  const groups = useQuery(modelKeyGroupsQuery(session?.audience === 'customer' ? owner : undefined))
  const mutation = useMutation({
    gcTime: 0,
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
      setIssued((previous) => {
        const next = { ...previous }
        if (
          command.type === 'rotate' ||
          command.type === 'revoke' ||
          (command.type === 'toggle' && command.record.enabled)
        )
          delete next[command.record.id]
        if ('key' in result) {
          const value = disclosedSecret(result)
          if (value) next[result.key.id] = value
        }
        return next
      })
      pendingCommand.current = null
      setEditor(null)
      setConfirmation(null)
      if ('key' in result && !disclosedSecret(result)) toast.warning(tr('secretUnavailable'))
      else toast.success(tr('saved'))
      void client.invalidateQueries({
        queryKey: ['model-keys', command.owner],
      })
    },
    onError: (error, command) => {
      if (useIdentitySession.getState().session?.id === command.owner)
        {
          toast.error(error.message, { id: 'model-key-request' })
          if (command.type === 'create') void groups.refetch()
        }
    },
  })
  const secret = mutation.data && 'key' in mutation.data && mutation.variables?.owner === owner
    ? disclosedSecret(mutation.data)
    : null
  const secretLink = secret && mutation.data && 'key' in mutation.data && mutation.data.key.enabled
    ? ccsLink(mutation.data.key.name, secret)
    : null
  async function copySecret(value: string, message = tr('copied')) {
    if (!value || useIdentitySession.getState().session?.id !== owner) return
    try {
      await navigator.clipboard.writeText(value)
      toast.success(message)
    } catch {
      toast.error(tr('copyFailed'))
    }
  }
  function ccsLink(name: string, secret: string) {
    const endpoint = site.data?.endpoint.trim() || window.location.origin
    try {
      return ccSwitchImportLink(`Ovload · ${name}`, endpoint, secret)
    } catch {
      return null
    }
  }
  const sendCommand = (command: Command) => {
    if (!owner || mutation.isPending) return
    if (command.type === 'create') {
      if (groups.isError || !groups.data?.some(({ id }) => id === command.group)) return
    } else if (!keys.data || keys.isError) {
      return
    }
    mutation.mutate({ ...command, owner })
  }
  const actionLabel = (type: KeyAction, record: ModelKey) =>
    tr(type === 'toggle' ? record.enabled ? 'disable' : 'enable' : type)
  const restoreActionFocus: ComponentProps<typeof DialogContent>['onCloseAutoFocus'] = (event) => {
    const id = actionKeyId.current
    if (!id) return
    actionKeyId.current = null
    event.preventDefault()
    const triggers = main.current?.querySelectorAll<HTMLButtonElement>(
      `[data-key-actions="${CSS.escape(id)}"]`
    )
    const visibleTrigger = Array.from(triggers ?? []).find(
      (trigger) => !trigger.disabled && trigger.getClientRects().length > 0
    )
    const target = visibleTrigger ?? main.current
    target?.focus()
  }
  function actions(record: ListedModelKey, mobile: boolean) {
    if (record.revoked_at) return null
    return (
      <ApiKeyActions
        record={record}
        expired={!!record.expires_at && Date.parse(record.expires_at) <= now}
        disabled={mutation.isPending || keys.isRefetchError}
        toggleLabel={actionLabel('toggle', record)}
        mobile={mobile}
        exportLink={(value) => ccsLink(record.name, value)}
        issuedKey={issued[record.id]}
        onOpenDialog={(type) => {
          actionKeyId.current = record.id
          if (type === 'edit') setEditor({ record })
          else setConfirmation({ type, record })
        }}
      />
    )
  }
  return (
    <Main ref={main} fixed id='content' className='min-h-0'>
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
              className={`size-4 ${keys.isFetching ? 'motion-safe:animate-spin' : ''}`}
            />
          </Button>
          <Button
            size='sm'
            disabled={!groups.data?.length || groups.isError || mutation.isPending}
            onClick={() => setEditor({})}
          >
            <Plus className='size-4' />
            {tr('create')}
          </Button>
        </div>
      </div>
      {keys.isRefetchError && (
        <QueryState error={keys.error} retry={keys.refetch} busy={keys.isFetching} />
      )}
      <ApiKeyTable
        copyKey={(record) => {
          const value = issued[record.id]
          const label = tr(value ? 'copyFullKey' : 'copyOptions')
          return (
            <Button
              type='button'
              variant='ghost'
              size='icon'
              className='size-8 shrink-0'
              title={label}
              aria-label={label + ': ' + record.name}
              aria-haspopup={value ? undefined : 'dialog'}
              onClick={() => value ? void copySecret(value) : setCopyTarget(record)}
            >
              <Copy aria-hidden='true' />
            </Button>
          )
        }}
        tableState={{
          pagination,
          sorting,
          total: knownTotal,
          onPaginationChange: (change) => setPagination((current) => {
            const next = typeof change === 'function' ? change(current) : change
            return next.pageSize === current.pageSize ? next : { ...next, pageIndex: 0 }
          }),
          onSortingChange: (change) => {
            setSorting(change)
            setPagination((value) => ({ ...value, pageIndex: 0 }))
          },
        }}
        filters={filters}
        onFilterChange={(next) => {
          setFilters(next)
          setPagination((value) => ({ ...value, pageIndex: 0 }))
        }}
        data={keys.data?.items ?? []}
        groups={groups.data ?? []}
        loading={keys.isPending || keys.isFetching}
        error={keys.isLoadingError ? <QueryState error={keys.error} retry={keys.refetch} /> : undefined}
        now={now}
        actions={actions}
      />
      {groups.isPending ? (
        <Skeleton aria-label={tr('loadingGroups')} className='h-5 w-40 max-w-full' />
      ) : (groups.isError || !groups.data?.length) && (
        <RequestErrorToast
          warning={!groups.isError}
          message={tr(groups.isError ? 'groupsFailed' : 'noGroups')}
          retry={groups.refetch}
          retryLabel={tr('refresh')}
          busy={groups.isFetching}
        />
      )}
      <Dialog open={!!copyTarget} onOpenChange={(open) => { if (!open) setCopyTarget(null) }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{tr('copyOptions')}</DialogTitle>
            <DialogDescription>{tr('copyUnavailable')}</DialogDescription>
          </DialogHeader>
          <p className='break-all text-sm'>{copyTarget?.name} · <code>{copyTarget?.prefix}••••••</code></p>
          <Button
            variant='outline'
            onClick={() => {
              if (copyTarget) void copySecret(copyTarget.prefix, tr('prefixCopied'))
              setCopyTarget(null)
            }}
          >
            <Copy aria-hidden='true' />
            {tr('copyPrefix')}
          </Button>
        </DialogContent>
      </Dialog>
      {editor && (
        <KeyEditor
          record={editor.record}
          groups={groups.data ?? []}
          pending={mutation.isPending}
          saveDisabled={editor.record
            ? !keys.data || keys.isError
            : !groups.data?.length || groups.isError}
          onClose={() => setEditor(null)}
          onCloseAutoFocus={restoreActionFocus}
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
        onCloseAutoFocus={restoreActionFocus}
        onOpenChange={(open) => {
          if (!open && !mutation.isPending) setConfirmation(null)
        }}
        title={confirmation ? actionLabel(confirmation.type, confirmation.record) : tr('revoke')}
        desc={confirmation ? <><strong className='wrap-anywhere'>{confirmation.record.name} ({confirmation.record.prefix})</strong>{confirmation.type !== 'toggle' && <span className='mt-2 block'>{tr(confirmation.type === 'rotate' ? 'rotateWarning' : 'revokeWarning')}</span>}</> : ''}
        disabled={!keys.data || keys.isError}
        confirmText={confirmation ? actionLabel(confirmation.type, confirmation.record) : tr('revoke')}
        destructive={confirmation?.type !== 'toggle' || confirmation.record.enabled}
        isLoading={mutation.isPending}
        handleConfirm={() => {
          if (confirmation) sendCommand(confirmation)
        }}
      />
      <Dialog
        open={!!secret}
        onOpenChange={(open) => {
          if (!open) mutation.reset()
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{tr('newSecret')}</DialogTitle>
            <DialogDescription>{tr('secretWarning')}</DialogDescription>
          </DialogHeader>
          <Input
            aria-label={tr('key')}
            readOnly
            value={secret ?? ''}
            onFocus={(event) => event.currentTarget.select()}
            className='min-w-0 font-mono text-xs'
          />
          {secretLink && (
            <p className='text-xs text-muted-foreground'>
              {tr('ccsRequirement')}{' '}
              <a href='https://github.com/farion1231/cc-switch'
                target='_blank' rel='noopener noreferrer'
                className='font-medium text-primary underline underline-offset-4'>
                {tr('ccsInstall')}
              </a>
            </p>
          )}
          <div className='flex flex-col-reverse gap-2 sm:flex-row sm:justify-end'>
            <Button asChild variant='outline'><Link to='/user/developer'>{t('helpCenter.title')}</Link></Button>
            {secretLink && (
              <Button asChild variant='outline'>
                <a href={secretLink}><ExternalLink aria-hidden='true' />{tr('exportCcs')}</a>
              </Button>
            )}
            <Button type='button' onClick={() => secret && copySecret(secret)}>
              <Copy aria-hidden='true' />
              {tr('copyFullKey')}
            </Button>
          </div>
        </DialogContent>
      </Dialog>
    </Main>
  )
}

function ApiKeyActions({
  record,
  expired,
  disabled,
  toggleLabel,
  mobile,
  issuedKey,
  exportLink,
  onOpenDialog,
}: {
  record: ListedModelKey
  expired: boolean
  disabled: boolean
  toggleLabel: string
  mobile: boolean
  issuedKey?: string
  exportLink: (value: string) => string | null
  onOpenDialog: (type: 'edit' | KeyAction) => void
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`liveKeys.${key}`)
  const [pasting, setPasting] = useState(false)
  const [input, setInput] = useState('')
  const value = input.trim()
  const matches = value.startsWith(record.prefix) && value.length > record.prefix.length && !/\s|•/.test(value)
  const available = record.enabled && !expired && !disabled
  const direct = available && issuedKey ? exportLink(issuedKey) : null
  const manual = available && matches ? exportLink(value) : null
  const label = tr('exportDetails')
  const openingDialog = useRef(false)
  const openDialog = (type: 'edit' | KeyAction) => {
    openingDialog.current = true
    onOpenDialog(type)
  }

  return (
    <div className='inline-flex shrink-0 items-center gap-0.5 align-middle'>
      {!mobile && (
        direct ? (
          <Button asChild variant='ghost' size='icon-sm'>
            <a href={direct} title={label} aria-label={label + ': ' + record.name}>
              <ExternalLink aria-hidden='true' />
            </a>
          </Button>
        ) : (
          <Button type='button' variant='ghost' size='icon-sm' disabled={!available}
            title={label} aria-label={label + ': ' + record.name} onClick={() => setPasting(true)}>
            <ExternalLink aria-hidden='true' />
          </Button>
        )
      )}
      {pasting && available && (
        <Dialog open onOpenChange={() => { setInput(''); setPasting(false) }}>
          <DialogContent>
            <DialogHeader>
              <DialogTitle>{label}</DialogTitle>
              <DialogDescription>{tr('pasteCcs')}</DialogDescription>
            </DialogHeader>
            <p className='break-all text-sm'>{record.name} · {record.prefix}••••••</p>
            <Input type='password' autoComplete='off' aria-label={tr('key')}
              placeholder={tr('key')} value={input} onChange={(event) => setInput(event.target.value)} />
            {value && !manual && <p role='alert' className='text-sm text-destructive'>
              {tr('wrongPrefix')}
            </p>}
            <p className='text-xs text-muted-foreground'>{tr('ccsRequirement')}</p>
            {manual ? (
              <Button asChild><a href={manual}>{tr('exportCcs')}</a></Button>
            ) : <Button disabled>{tr('exportCcs')}</Button>}
          </DialogContent>
        </Dialog>
      )}
      <Button asChild variant='ghost' size='icon-sm' className='size-11 lg:size-8'>
        <Link
          to='/user/developer'
          hash='quick-start'
          title={tr('usageExamples')}
          aria-label={`${tr('usageExamples')}: ${record.name}`}
        >
          <SquareTerminal aria-hidden='true' />
        </Link>
      </Button>
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <Button
            type='button'
            variant='ghost'
            size='icon-sm'
            className='size-11 data-[state=open]:bg-muted lg:size-8'
            aria-label={`${tr('actions')}: ${record.name}`}
            data-key-actions={record.id}
            disabled={disabled && !mobile}
          >
            <DotsHorizontalIcon aria-hidden='true' />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align='end'
          className='w-max min-w-40'
          onCloseAutoFocus={(event) => {
            if (openingDialog.current) event.preventDefault()
            openingDialog.current = false
          }}
        >
          {mobile && (direct ? (
            <DropdownMenuItem asChild><a href={direct}>{label}</a></DropdownMenuItem>
          ) : (
            <DropdownMenuItem disabled={!available} onSelect={() => setPasting(true)}>{label}</DropdownMenuItem>
          ))}
          <DropdownMenuItem disabled={disabled} onSelect={() => openDialog('edit')}>
            {tr('edit')}
          </DropdownMenuItem>
          <DropdownMenuItem disabled={disabled || expired} onSelect={() => openDialog('toggle')}>
            {toggleLabel}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            disabled={disabled || expired || !record.enabled}
            onSelect={() => openDialog('rotate')}
          >
            {tr('rotate')}
          </DropdownMenuItem>
          <DropdownMenuItem
            variant='destructive'
            disabled={disabled}
            onSelect={() => openDialog('revoke')}
          >
            {tr('revoke')}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}
