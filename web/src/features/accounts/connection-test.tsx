import { useEffect, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import {
  Download,
  Expand,
  ImageIcon,
  Loader2,
  Play,
  RefreshCw,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  AccountConnectionTestError,
  testAccountConnection,
} from '@/api/account-connection-test'
import { upstreamAccounts, type UpstreamAccount } from '@/api/upstream-accounts'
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
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { RequestErrorToast } from '@/components/request-error-toast'
import { AccountIdentity, AccountProvider, AccountStatus } from './presentation'
import { invalidateAccountQueries } from './query-cache'

const REASONING_OPTIONS = [
  { value: 'default', labelKey: 'reasoningDefault' },
  { value: 'none', labelKey: 'reasoningNone' },
  { value: 'low', labelKey: 'reasoningLow' },
  { value: 'medium', labelKey: 'reasoningMedium' },
  { value: 'high', labelKey: 'reasoningHigh' },
  { value: 'xhigh', labelKey: 'reasoningXhigh' },
] as const

export function AccountConnectionTest({
  account,
  onClose,
}: {
  account: UpstreamAccount
  onClose: () => void
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`upstreamAccounts.${key}`)
  const client = useQueryClient()
  const owner = useIdentitySession((state) => state.session?.id)
  const [mode, setMode] = useState<'regular' | 'compact'>('regular')
  const [reasoningEffort, setReasoningEffort] = useState<string>('default')
  const [failureMessage, setFailureMessage] = useState('')
  const [diagnostic, setDiagnostic] = useState<AccountConnectionTestError['diagnostic']>()
  const [started, setStarted] = useState<number | null>(null)
  const [finished, setFinished] = useState<number | null>(null)
  const [syncing, setSyncing] = useState(false)
  const [model, setModel] = useState('')
  const [pending, setPending] = useState(false)
  const [output, setOutput] = useState('')
  const [prompt, setPrompt] = useState('hi')
  const [images, setImages] = useState<string[]>([])
  const [preview, setPreview] = useState<string | null>(null)
  const [previewOpen, setPreviewOpen] = useState(false)
  const catalog = useQuery({
    queryKey: ['account-test-models', owner, account.id],
    queryFn: ({ signal }) => upstreamAccounts.testModels(account.id, signal),
    enabled: !!owner,
    retry: false,
    gcTime: 15 * 60_000,
    staleTime: 5 * 60_000,
    refetchOnWindowFocus: false,
  })
  const models = catalog.data?.models ?? []
  const labelCounts = new Map<string, number>()
  for (const item of models) {
    if (item.label) {
      labelCounts.set(item.label, (labelCounts.get(item.label) ?? 0) + 1)
    }
  }
  const modelOptionLabel = (item: { id: string; label?: string }) =>
    item.label &&
    item.label !== item.id &&
    (labelCounts.get(item.label) ?? 0) > 1
      ? `${item.label} (${item.id})`
      : item.label || item.id
  const selected =
    models.find((item) => item.id === model)?.id ?? models[0]?.id ?? ''
  const selectedModel = models.find((item) => item.id === selected)
  const imageTest = selectedModel?.kind === 'image'
  const selectedMode = selectedModel?.compact ? mode : 'regular'
  const controller = useRef<AbortController | null>(null)
  useEffect(() => () => controller.current?.abort(), [])
  const close = () => {
    controller.current?.abort()
    onClose()
  }
  async function syncModels() {
    setSyncing(true)
    try {
      await upstreamAccounts.syncModels(account.id)
      await invalidateAccountQueries(client, owner)
    } catch (error) {
      toast.error(error instanceof Error ? error.message : tr('failed'))
    } finally {
      setSyncing(false)
    }
  }
  async function run() {
    if (
      pending ||
      syncing ||
      catalog.isFetching ||
      catalog.isError ||
      !selected
    )
      return
    const abort = new AbortController()
    controller.current = abort
    setPending(true)
    setFailureMessage('')
    setDiagnostic(undefined)
    setStarted(Date.now())
    setFinished(null)
    setOutput('')
    setImages([])
    try {
      await testAccountConnection(
        account.id,
        selected,
        abort.signal,
        (text) => setOutput((previous) => (previous + text).slice(-32000)),
        {
          prompt,
          mode: selectedMode,
          reasoningEffort: imageTest ? undefined : reasoningEffort,
          onImage: (url) =>
            setImages((previous) =>
              previous.includes(url) ? previous : [...previous, url].slice(0, 4)
            ),
        }
      )
    } catch (error) {
      const message = error instanceof Error ? error.message : tr('failed')
      if (!abort.signal.aborted) {
        if (error instanceof AccountConnectionTestError) {
          const { diagnostic } = error
          setDiagnostic(diagnostic)
          const fields = [
            [tr('requestId'), diagnostic.probeId],
            [tr('testFailureSource'), diagnostic.source],
            [tr('status'), diagnostic.upstreamStatus && `HTTP ${diagnostic.upstreamStatus}`],
            [tr('testSendState'), diagnostic.sendState],
            [tr('testErrorCode'), diagnostic.providerErrorCode ?? diagnostic.gatewayErrorCode],
            [tr('testErrorType'), diagnostic.providerErrorType],
          ]
          setFailureMessage(
            [
              message,
              ...fields.flatMap(([label, value]) =>
                value ? [`${label} · ${value}`] : []
              ),
            ].join('\n')
          )
        } else {
          setFailureMessage(message)
        }
      }
      if (
        !abort.signal.aborted &&
        useIdentitySession.getState().session?.id === owner
      )
        toast.error(message)
    } finally {
      if (!abort.signal.aborted) {
        setPending(false)
        setFinished(Date.now())
      }
      void invalidateAccountQueries(client, owner)
    }
  }

  const elapsedDisplay =
    started && finished
      ? `${new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 }).format((finished - started) / 1000)} s`
      : null

  return (
    <>
      <Dialog
        open
        onOpenChange={(open) => {
          if (!open) close()
        }}
      >
        <DialogContent
          className='flex max-h-[calc(100dvh-2rem)] w-[min(calc(100%-2rem),36rem)] max-w-none flex-col gap-4 sm:max-w-none'
          onOpenAutoFocus={(event) => {
            event.preventDefault()
            document.getElementById('account-test-model')?.focus()
          }}
        >
          <DialogHeader>
            <DialogTitle>{tr('testAccountConnection')}</DialogTitle>
            <DialogDescription className='sr-only'>
              {tr('testReadyHint')}
            </DialogDescription>
          </DialogHeader>
          <div className='flex flex-wrap items-center justify-between gap-3 rounded-lg bg-muted/40 p-3.5'>
            <div className='flex min-w-0 items-center gap-3'>
              <AccountProvider account={account} />
              <AccountIdentity account={account} />
            </div>
            <AccountStatus account={account} />
          </div>
          <form
            id='account-test'
            className='min-h-0 flex-1 space-y-4 overflow-y-auto pr-1'
            onSubmit={(event) => {
              event.preventDefault()
              void run()
            }}
          >
            <div className='space-y-2'>
              <div className='flex items-center justify-between gap-3'>
                <Label htmlFor='account-test-model'>{tr('testModel')}</Label>
                <Button
                  type='button'
                  size='icon-sm'
                  variant='ghost'
                  title={tr('syncModels')}
                  aria-label={tr('syncModels')}
                  disabled={pending || syncing || catalog.isFetching}
                  onClick={() => void syncModels()}
                >
                  <RefreshCw
                    className={syncing ? 'size-4 animate-spin' : 'size-4'}
                  />
                </Button>
              </div>
              <div
                className={
                  imageTest
                    ? 'grid grid-cols-1 gap-2'
                    : 'grid grid-cols-1 gap-2 sm:grid-cols-[minmax(0,1fr)_8.5rem]'
                }
              >
                <Select
                  value={selected}
                  onValueChange={(value) => {
                    setModel(value)
                    setOutput('')
                    setImages([])
                    setStarted(null)
                    setFinished(null)
                    setMode('regular')
                    setPrompt(
                      models.find((item) => item.id === value)?.kind === 'image'
                        ? tr('imagePromptDefault')
                        : 'hi'
                    )
                    setFailureMessage('')
                  }}
                  disabled={
                    pending ||
                    syncing ||
                    catalog.isFetching ||
                    catalog.isError ||
                    !models.length
                  }
                >
                  <SelectTrigger id='account-test-model' className='w-full'>
                    <SelectValue
                      placeholder={tr(
                        catalog.isFetching ? 'loading' : 'models'
                      )}
                    />
                  </SelectTrigger>
                  <SelectContent>
                    {models.map((item) => (
                      <SelectItem key={item.id} value={item.id}>
                        {modelOptionLabel(item)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                {!imageTest && (
                  <Select
                    value={reasoningEffort}
                    onValueChange={setReasoningEffort}
                    disabled={pending || syncing || !selected}
                  >
                    <SelectTrigger
                      id='account-test-reasoning'
                      aria-label={tr('reasoningEffort')}
                      className='w-full'
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {REASONING_OPTIONS.map((option) => (
                        <SelectItem key={option.value} value={option.value}>
                          {tr(option.labelKey)}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                )}
              </div>
              <RequestErrorToast
                message={catalog.error?.message}
                retry={() => catalog.refetch()}
              />
            </div>

            <div className='space-y-2'>
              <Label htmlFor='account-test-prompt'>
                {tr(imageTest ? 'imagePrompt' : 'testPrompt')}
              </Label>
              <Textarea
                id='account-test-prompt'
                rows={imageTest ? 2 : 3}
                value={prompt}
                onChange={(event) => setPrompt(event.target.value)}
                maxLength={2000}
                disabled={pending}
                placeholder={tr(
                  imageTest ? 'imagePromptDefault' : 'testPromptDefault'
                )}
                className='min-h-16 resize-y'
              />
            </div>

            {selectedModel?.compact && (
              <div className='space-y-2'>
                <Label htmlFor='account-test-mode'>{tr('testMode')}</Label>
                <Select
                  value={selectedMode}
                  disabled={pending || syncing || !selected}
                  onValueChange={(value) => {
                    setMode(value as 'regular' | 'compact')
                    setOutput('')
                    setFailureMessage('')
                    setStarted(null)
                    setFinished(null)
                  }}
                >
                  <SelectTrigger id='account-test-mode' className='w-full'>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value='regular'>{tr('regularTest')}</SelectItem>
                    <SelectItem value='compact'>{tr('compactTest')}</SelectItem>
                  </SelectContent>
                </Select>
              </div>
            )}

            {/* Unified Output / Image Preview Card */}
            <div className='overflow-hidden rounded-xl border bg-card'>
              <div className='flex items-center justify-between gap-2 border-b bg-muted/30 px-3.5 py-2 text-xs'>
                <div className='flex items-center gap-2 font-medium text-muted-foreground'>
                  {pending ? (
                    <>
                      <Loader2 className='size-3.5 animate-spin text-primary' />
                      <span>{imageTest ? tr('testGeneratingImage') : tr('testAwaitingResponse')}</span>
                    </>
                  ) : failureMessage ? (
                    <Badge variant='destructive' className='h-5 text-[11px]'>
                      {tr('testFailed')}
                    </Badge>
                  ) : images.length > 0 || output ? (
                    <Badge variant='success' className='h-5 text-[11px]'>
                      {imageTest ? tr('testImageComplete') : tr('testResponseComplete')}
                    </Badge>
                  ) : (
                    <span>{imageTest ? tr('testImagePreview') : tr('testOutput')}</span>
                  )}
                </div>
                <div className='flex items-center gap-1.5'>
                  {elapsedDisplay && (
                    <span className='font-mono text-xs text-muted-foreground tabular-nums'>
                      {elapsedDisplay}
                    </span>
                  )}
                  {images.length === 1 && (
                    <>
                      <Button
                        type='button'
                        size='icon-xs'
                        variant='ghost'
                        title={tr('imagePreview')}
                        aria-label={tr('imagePreview')}
                        onClick={() => {
                          setPreview(images[0])
                          setPreviewOpen(true)
                        }}
                      >
                        <Expand className='size-3.5' />
                      </Button>
                      <Button
                        type='button'
                        size='icon-xs'
                        variant='ghost'
                        title={tr('testDownloadImage')}
                        aria-label={tr('testDownloadImage')}
                        asChild
                      >
                        <a href={images[0]} download={`${selected || 'image'}.png`}>
                          <Download className='size-3.5' />
                        </a>
                      </Button>
                    </>
                  )}
                </div>
              </div>

              {imageTest ? (
                <div
                  role='log'
                  aria-label={tr('testOutput')}
                  aria-live='polite'
                  className='p-3.5'
                >
                  {pending && images.length === 0 ? (
                    <div className='flex h-52 flex-col items-center justify-center gap-2.5 rounded-lg border border-dashed bg-muted/25 text-xs text-muted-foreground'>
                      <Loader2 className='size-6 animate-spin text-primary/70' />
                      <span>{tr('testDrawingImage')}</span>
                    </div>
                  ) : images.length > 0 ? (
                    <div className='space-y-3'>
                      <div
                        className={
                          images.length > 1
                            ? 'grid grid-cols-2 gap-3'
                            : 'flex justify-center'
                        }
                      >
                        {images.map((url, index) => (
                          <button
                            key={url}
                            type='button'
                            onClick={() => {
                              setPreview(url)
                              setPreviewOpen(true)
                            }}
                            aria-label={`${tr('imagePreview')} ${index + 1}`}
                            className='group relative overflow-hidden rounded-lg border bg-muted/25 p-2 transition-colors hover:border-primary/40'
                          >
                            <img
                              src={url}
                              alt={tr('imagePreview')}
                              onError={() => {
                                toast.error(tr('testFailed'))
                              }}
                              referrerPolicy='no-referrer'
                              className='max-h-60 w-full rounded object-contain transition-transform duration-200 group-hover:scale-[1.02]'
                            />
                            <span className='pointer-events-none absolute right-2 bottom-2 inline-flex items-center gap-1 rounded-md bg-background/85 px-2 py-0.5 text-[11px] font-medium text-foreground opacity-0 shadow-xs backdrop-blur-xs transition-opacity group-hover:opacity-100'>
                              <Expand className='size-3' />
                              {tr('testViewImage')}
                            </span>
                          </button>
                        ))}
                      </div>
                      {output && (
                        <div className='rounded-md bg-muted/30 px-3 py-2 text-xs break-words whitespace-pre-wrap text-muted-foreground'>
                          {output}
                        </div>
                      )}
                      {failureMessage && (
                        <div className='break-words whitespace-pre-wrap text-xs text-destructive'>
                          {failureMessage}
                        </div>
                      )}
                    </div>
                  ) : failureMessage ? (
                    <div className='rounded-lg border border-destructive/30 bg-destructive/5 px-3.5 py-3 text-xs break-words whitespace-pre-wrap text-destructive'>
                      {failureMessage}
                    </div>
                  ) : (
                    <div className='flex h-44 flex-col items-center justify-center gap-2 rounded-lg border border-dashed bg-muted/20 text-xs text-muted-foreground'>
                      <ImageIcon className='size-6 text-muted-foreground/50' />
                      <span>{t('upstreamAccounts.testImageReady', { action: tr('startTest') })}</span>
                    </div>
                  )}
                </div>
              ) : (
                <div
                  role='log'
                  aria-label={tr('testOutput')}
                  aria-live='polite'
                  className='h-40 overflow-auto p-3.5 font-mono text-xs break-words whitespace-pre-wrap tabular-nums'
                >
                  {output ? (
                    <div>{output}</div>
                  ) : failureMessage ? (
                    <div className='text-destructive'>{failureMessage}</div>
                  ) : (
                    <span className='text-muted-foreground/60'>
                      {pending ? tr('testAwaitingFirstToken') : tr('testReadyHint')}
                    </span>
                  )}
                  {output && failureMessage && (
                    <div className='mt-2 text-destructive'>
                      {failureMessage}
                    </div>
                  )}
                </div>
              )}
            </div>
            {diagnostic?.upstreamBody && (
              <details className='min-w-0 rounded-md border p-3 text-sm'>
                <summary className='cursor-pointer font-medium'>{tr('testUpstreamBody')}</summary>
                {diagnostic.upstreamContentType && (
                  <p className='mt-2 break-all text-xs text-muted-foreground'>
                    {diagnostic.upstreamContentType}
                  </p>
                )}
                <pre className='mt-2 max-h-48 overflow-auto break-all whitespace-pre-wrap text-xs' tabIndex={0}>
                  {diagnostic.upstreamBody}
                </pre>
              </details>
            )}
          </form>
          <DialogFooter>
            <Button variant='outline' onClick={close}>
              {pending ? tr('stop') : t('common.close')}
            </Button>
            <Button
              form='account-test'
              type='submit'
              disabled={
                pending ||
                syncing ||
                catalog.isFetching ||
                catalog.isError ||
                !selected
              }
            >
              {pending ? (
                <Loader2 className='size-4 animate-spin' />
              ) : (
                <Play className='size-4' />
              )}
              {tr('startTest')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <Dialog open={previewOpen} onOpenChange={setPreviewOpen}>
        <DialogContent className='sm:max-w-4xl'>
          <DialogHeader>
            <DialogTitle>{tr('imagePreview')}</DialogTitle>
            <DialogDescription className='sr-only'>
              {account.name}
            </DialogDescription>
          </DialogHeader>
          {preview && (
            <img
              src={preview}
              alt={tr('imagePreview')}
              referrerPolicy='no-referrer'
              className='max-h-[75dvh] w-full rounded-lg bg-muted/20 object-contain'
            />
          )}
        </DialogContent>
      </Dialog>
    </>
  )
}
