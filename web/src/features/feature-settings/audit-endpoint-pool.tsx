import { useRef, useState, type ReactNode } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, Pencil, Plus, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { integrations } from '@/api/integrations'
import { proxies } from '@/api/proxies'
import { useIdentitySession } from '@/stores/identity-session'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { ConfigurationSection } from '@/components/configuration-section'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { endpointSchema, auditErrorKey, type AuditNode, type AuditErrors } from './audit-draft'
import { Field, Choice } from './audit-fields'
import type { AuditCredentials } from './audit-options-dialog'

function IconAction({
  label,
  children,
  disabled,
  onClick,
}: {
  label: string
  children: ReactNode
  disabled?: boolean
  onClick: () => void
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          type='button'
          size='icon'
          variant='ghost'
          aria-label={label}
          disabled={disabled}
          onClick={onClick}
        >
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}
export function EndpointPool({
  value,
  onChange,
  errors,
  credentials,
}: {
  value: AuditNode[]
  onChange: (value: AuditNode[]) => void
  errors: AuditErrors
  credentials: AuditCredentials
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t('auditSettings.' + key)
  const [editor, setEditor] = useState<AuditNode | null>(null)
  const [initial, setInitial] = useState<AuditNode | null>(null)
  const [editorErrors, setEditorErrors] = useState<AuditErrors>({})
  const [removing, setRemoving] = useState<AuditNode | null>(null)
  const owner = useIdentitySession((s) => s.session?.id)
  const proxyOptions = useQuery({
    queryKey: ['audit-proxy-options', owner],
    queryFn: async ({ signal }) => {
      const items = []
      let page = 1
      let pages: number
      do {
        const r = await proxies.list(
          new URLSearchParams({ page: String(page), pageSize: '200' }),
          signal
        )
        items.push(...r.items)
        pages = r.page.totalPages
        page++
      } while (page <= pages)
      return items
    },
    enabled: !!owner,
  })
  const [apiKey, setApiKey] = useState<string | null>('')
  const initialApiKey = useRef<string | null>('')
  const [probes, setProbes] = useState<Record<string, string>>({})
  const [probing, setProbing] = useState<string | null>(null)
  async function probe(id: string) {
    setProbing(id)
    try {
      const result = await integrations.auditTest(id)
      setProbes((v) => ({ ...v, [id]: `${result.latencyMs} ms` }))
    } catch (error) {
      setProbes((v) => ({ ...v, [id]: t('integrationSettings.testFailed') }))
      toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      setProbing(null)
    }
  }
  const restoreRef = useRef<HTMLButtonElement | null>(null)
  const addRef = useRef<HTMLButtonElement>(null)
  const dialogRef = useRef<HTMLFormElement>(null)
  const open = (item: AuditNode, button: HTMLButtonElement | null) => {
    initialApiKey.current =
      credentials.draft[item.id] === undefined ? '' : credentials.draft[item.id]
    setApiKey(initialApiKey.current)
    restoreRef.current = button
    setEditor({ ...item })
    setInitial({ ...item })
    setEditorErrors({})
  }
  function apply() {
    const result = endpointSchema.safeParse(editor)
    if (!result.success) {
      setEditorErrors(
        Object.fromEntries(
          result.error.issues.map((issue) => [
            issue.path.join('.'),
            auditErrorKey(issue.message),
          ])
        )
      )
      toast.error(tr(auditErrorKey(result.error.issues[0].message)), {
        id: 'audit-endpoint-validation',
      })
      requestAnimationFrame(() =>
        dialogRef.current
          ?.querySelector<HTMLElement>('[aria-invalid="true"]')
          ?.focus()
      )
      return
    }
    onChange(
      value.some((item) => item.id === result.data.id)
        ? value.map((item) => (item.id === result.data.id ? result.data : item))
        : [...value, result.data]
    )
    if (apiKey !== '') credentials.set(result.data.id, apiKey)
    setProbes((previous) => {
      const next = { ...previous }
      delete next[result.data.id]
      return next
    })
    setEditor(null)
  }
  function move(index: number, offset: number) {
    const next = [...value]
    ;[next[index], next[index + offset]] = [next[index + offset], next[index]]
    onChange(next)
  }
  return (
    <>
      <ConfigurationSection
        title={tr('pool')}
        action={
          <Button
            ref={addRef}
            type='button'
            size='sm'
            variant='outline'
            disabled={value.length >= 20}
            onClick={(event) =>
              open(
                {
                  id: crypto.randomUUID(),
                  name: '',
                  baseUrl: 'https://api.typesafe.ai',
                  model: 'jev-latest',
                  timeoutMs: '3000',
                  stateCharLimit: '16000',
                  proxyId: 'direct',
                  enabled: true,
                },
                event.currentTarget
              )
            }
          >
            <Plus className='size-4' aria-hidden='true' />
            {tr('addNode')}
          </Button>
        }
      >
        <div
          data-audit-field={'shared.endpoints'}
          tabIndex={-1}
          aria-invalid={Object.keys(errors).some((key) =>
            key.startsWith('shared.endpoints')
          )}
          className='rounded-lg border'
        >
          <ul aria-label={tr('pool')} className='divide-y md:hidden'>
            {!value.length && (
              <li className='p-4 text-sm text-muted-foreground'>{tr('noNodes')}</li>
            )}
            {value.map((item, index) => (
              <li key={item.id} className='min-w-0 space-y-2 p-3'>
                <div className='flex min-w-0 items-start justify-between gap-3'>
                  <div className='min-w-0'>
                    <p className='font-medium wrap-anywhere'>{item.name}</p>
                    <p className='text-sm wrap-anywhere text-muted-foreground'>{item.model}</p>
                  </div>
                  <Badge variant='outline'>{t(item.enabled ? 'common.enabled' : 'common.disabled')}</Badge>
                </div>
                <p className='text-xs wrap-anywhere text-muted-foreground'>{item.baseUrl}</p>
                <div className='flex flex-wrap gap-1'>
                  <Button
                    variant='outline'
                    type='button'
                    className='min-h-11'
                    onClick={(event) => open(item, event.currentTarget)}
                  >
                    {tr('editNode')}
                  </Button>
                  <Button
                    type='button'
                    variant='ghost'
                    className='min-h-11'
                    disabled={credentials.dirty || !!probing}
                    onClick={() => void probe(item.id)}
                  >
                    {probing === item.id ? t('common.loading') : (probes[item.id] ?? t('integrationSettings.testConnection'))}
                  </Button>
                  <Button type='button' size='icon' variant='ghost' className='size-11' aria-label={tr('moveUp') + ' ' + item.name} disabled={index === 0} onClick={() => move(index, -1)}>
                    <ArrowUp aria-hidden='true' />
                  </Button>
                  <Button type='button' size='icon' variant='ghost' className='size-11' aria-label={tr('moveDown') + ' ' + item.name} disabled={index === value.length - 1} onClick={() => move(index, 1)}>
                    <ArrowDown aria-hidden='true' />
                  </Button>
                  <Button type='button' size='icon' variant='ghost' className='size-11' aria-label={tr('deleteNode') + ' ' + item.name} onClick={(event) => {
                    restoreRef.current = event.currentTarget
                    setRemoving(item)
                  }}>
                    <Trash2 aria-hidden='true' />
                  </Button>
                </div>
              </li>
            ))}
          </ul>
          <Table containerClassName='hidden md:block' aria-label={tr('pool')} className='min-w-[760px]'>
            <TableHeader>
              <TableRow className='bg-muted/30'>
                <TableHead className='ps-4'>{tr('nodeName')}</TableHead>
                <TableHead>{tr('baseUrl')}</TableHead>
                <TableHead>{tr('model')}</TableHead>
                <TableHead>{tr('nodeStatus')}</TableHead>
                <TableHead className='text-right'>
                  {tr('enabledColumn')}
                </TableHead>
                <TableHead rowActions className='w-px'>
                  <span className='sr-only'>{tr('nodeActions')}</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {!value.length && (
                <TableRow>
                  <TableCell
                    colSpan={6}
                    className='h-24 text-center text-muted-foreground'
                  >
                    {tr('noNodes')}
                  </TableCell>
                </TableRow>
              )}
              {value.map((item, index) => (
                <TableRow key={item.id}>
                  <TableCell className='ps-4 font-medium'>
                    <div className='max-w-28 truncate' title={item.name}>
                      {item.name}
                    </div>
                  </TableCell>
                  <TableCell>
                    <div
                      className='max-w-44 truncate text-muted-foreground'
                      title={item.baseUrl}
                    >
                      {item.baseUrl}
                    </div>
                  </TableCell>
                  <TableCell>
                    <div className='max-w-44 truncate' title={item.model}>
                      {item.model}
                    </div>
                  </TableCell>
                  <TableCell>
                    <Button
                      type='button'
                      variant='outline'
                      size='sm'
                      disabled={credentials.dirty || !!probing}
                      title={
                        credentials.dirty
                          ? t('integrationSettings.saveFirst')
                          : t('integrationSettings.testConnection')
                      }
                      onClick={() => void probe(item.id)}
                    >
                      {probing === item.id
                        ? '...'
                        : (probes[item.id] ??
                          t('integrationSettings.testConnection'))}
                    </Button>
                  </TableCell>
                  <TableCell>
                    <div className='flex justify-end'>
                      <SwitchLabeled
                        size='sm'
                        containedMotion
                        checked={item.enabled}
                        aria-label={tr('nodeEnabled') + ' ' + item.name}
                        onCheckedChange={(enabled) =>
                          onChange(
                            value.map((node) =>
                              node.id === item.id ? { ...node, enabled } : node
                            )
                          )
                        }
                      />
                    </div>
                  </TableCell>
                  <TableCell rowActions>
                    <div className='flex justify-end gap-0.5'>
                      <IconAction
                        label={tr('moveUp') + ' ' + item.name}
                        disabled={index === 0}
                        onClick={() => move(index, -1)}
                      >
                        <ArrowUp aria-hidden='true' className='size-4' />
                      </IconAction>
                      <IconAction
                        label={tr('moveDown') + ' ' + item.name}
                        disabled={index === value.length - 1}
                        onClick={() => move(index, 1)}
                      >
                        <ArrowDown aria-hidden='true' className='size-4' />
                      </IconAction>
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <Button
                            type='button'
                            size='icon'
                            variant='ghost'
                            aria-label={tr('editNode') + ' ' + item.name}
                            onClick={(event) => open(item, event.currentTarget)}
                          >
                            <Pencil aria-hidden='true' className='size-4' />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>{tr('editNode')}</TooltipContent>
                      </Tooltip>
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <Button
                            type='button'
                            size='icon'
                            variant='ghost'
                            aria-label={tr('deleteNode') + ' ' + item.name}
                            onClick={(event) => {
                              restoreRef.current = event.currentTarget
                              setRemoving(item)
                            }}
                          >
                            <Trash2 aria-hidden='true' className='size-4' />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>{tr('deleteNode')}</TooltipContent>
                      </Tooltip>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      </ConfigurationSection>
      <Dialog
        open={!!editor}
        onOpenChange={(open) => {
          if (
            !open &&
            (JSON.stringify(editor) !== JSON.stringify(initial) ||
              apiKey !== initialApiKey.current)
          )
            toast.warning(tr('unsavedNode'), { id: 'audit-node-dirty' })
          else if (!open) setEditor(null)
        }}
      >
        <DialogContent
          className='flex max-h-[85dvh] flex-col gap-0 overflow-hidden p-0 sm:max-w-xl'
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            ;(restoreRef.current?.isConnected
              ? restoreRef.current
              : addRef.current
            )?.focus()
          }}
        >
          <DialogHeader className='shrink-0 border-b px-6 py-4'>
            <DialogTitle>
              {editor && value.some((item) => item.id === editor.id)
                ? tr('editNode')
                : tr('addNode')}
            </DialogTitle>
            <DialogDescription className='sr-only'>
              {tr('nodeConfiguration')}
            </DialogDescription>
          </DialogHeader>
          {editor && (
            <form
              ref={dialogRef}
              className='@container/audit flex min-h-0 flex-1 flex-col overflow-hidden'
              noValidate
              onSubmit={(event) => {
                event.preventDefault()
                event.stopPropagation()
                apply()
              }}
            >
              <div className='min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain px-6 py-4'>
              {(
                [
                  'name',
                  'baseUrl',
                  'model',
                  'timeoutMs',
                  'stateCharLimit',
                ] as const
              ).map((key) => (
                <Field
                  key={key}
                  path={key}
                  label={tr(key === 'name' ? 'nodeName' : key)}
                  value={editor[key] ?? ''}
                  placeholder={key === 'model' ? 'jev-X.Y.Z' : undefined}
                  errors={editorErrors}
                  min={
                    key === 'timeoutMs'
                      ? 100
                      : key === 'stateCharLimit'
                        ? 128
                        : undefined
                  }
                  max={
                    key === 'timeoutMs'
                      ? 30000
                      : key === 'stateCharLimit'
                        ? 100000
                        : undefined
                  }
                  onChange={(value) => {
                    setEditor({ ...editor, [key]: value })
                    setEditorErrors({})
                  }}
                />
              ))}
              <Choice
                path='proxyId'
                label={tr('proxyId')}
                value={editor.proxyId ?? 'direct'}
                options={[
                  { value: 'direct', label: tr('direct') },
                  ...(proxyOptions.data ?? [])
                    .filter((p) => p.enabled)
                    .map((p) => ({ value: p.id, label: p.name })),
                ]}
                onChange={(proxyId) => setEditor({ ...editor, proxyId })}
              />
              <div className='space-y-2'>
                <Label htmlFor='audit-node-api-key'>API Key</Label>
                <Input
                  id='audit-node-api-key'
                  type='password'
                  autoComplete='new-password'
                  maxLength={16384}
                  value={apiKey ?? ''}
                  onChange={(e) => setApiKey(e.target.value)}
                  placeholder={
                    credentials.has[editor.id]
                      ? t('integrationSettings.secretSaved')
                      : ''
                  }
                />
                {credentials.has[editor.id] && (
                  <Button
                    type='button'
                    size='sm'
                    variant='ghost'
                    onClick={() => setApiKey(null)}
                  >
                    {t('integrationSettings.clearSecret')}
                  </Button>
                )}
              </div>
              </div>
              <DialogFooter className='shrink-0 border-t px-6 py-4'>
                <Button
                  type='button'
                  variant='outline'
                  onClick={() => setEditor(null)}
                >
                  {t('common.cancel')}
                </Button>
                <Button type='submit'>{tr('applyNode')}</Button>
              </DialogFooter>
            </form>
          )}
        </DialogContent>
      </Dialog>
      <ConfirmDialog
        open={!!removing}
        onOpenChange={(open) => {
          if (!open) {
            setRemoving(null)
            restoreRef.current?.focus()
          }
        }}
        title={tr('deleteNode')}
        desc={<span className='sr-only'>{removing?.name}</span>}
        destructive
        confirmText={t('common.delete')}
        cancelBtnText={t('common.cancel')}
        handleConfirm={() => {
          onChange(value.filter((item) => item.id !== removing?.id))
          setRemoving(null)
          requestAnimationFrame(() => addRef.current?.focus())
        }}
      />
    </>
  )
}
