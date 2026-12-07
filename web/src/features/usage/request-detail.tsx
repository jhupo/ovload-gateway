import {
  useEffect,
  useRef,
  useState,
  type RefObject,
  type ReactNode,
} from 'react'
import { useQuery } from '@tanstack/react-query'
import { ChevronDown, Copy, Download } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  observability,
  type UsageDetail,
  type UsageRecord,
} from '@/api/observability'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { accountProviderLabel as providerLabel } from '@/lib/upstream-platforms'
import { formatUsd } from '@/lib/usd'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/ui/collapsible'
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { QueryState } from '@/components/query-state'
import { RequestErrorToast } from '@/components/request-error-toast'

const latencyMetrics = [
  'admissionDecisionMs',
  'accountSelectionWaitMs',
  'transportDecisionWaitMs',
  'wsConnectMs',
  'upstreamHeadersMs',
  'firstEventMs',
  'firstReasoningMs',
  'firstTextMs',
  'openaiProcessingMs',
  'upstreamResponseMs',
  'upstreamApiOverheadMs',
  'upstreamEngineMs',
] as const

function NetworkSection({
  title,
  count,
  defaultOpen = true,
  children,
}: {
  title: string
  count?: number
  defaultOpen?: boolean
  children: ReactNode
}) {
  const [open, setOpen] = useState(defaultOpen)
  return (
    <Collapsible
      open={open}
      onOpenChange={setOpen}
      className='overflow-hidden rounded-lg border border-border/70 bg-card'
    >
      <CollapsibleTrigger className='flex w-full items-center justify-between gap-2 bg-muted/30 px-3.5 py-2 text-left text-xs font-semibold text-foreground transition-colors hover:bg-muted/50'>
        <span className='flex items-center gap-1.5'>
          <ChevronDown
            className={`size-3.5 text-muted-foreground transition-transform ${open ? '' : '-rotate-90'}`}
          />
          {title}
          {count !== undefined && (
            <span className='font-mono text-[11px] font-normal text-muted-foreground'>
              ({count})
            </span>
          )}
        </span>
      </CollapsibleTrigger>
      <CollapsibleContent className='border-t border-border/60'>
        {children}
      </CollapsibleContent>
    </Collapsible>
  )
}

function KeyValueList({
  rows,
  onCopy,
}: {
  rows: [string, ReactNode, string?][]
  onCopy?: (value: string) => void
}) {
  if (!rows.length) {
    return (
      <p className='px-3.5 py-4 text-xs text-muted-foreground'>—</p>
    )
  }
  return (
    <dl className='divide-y divide-border/50 text-xs'>
      {rows.map(([label, value, copyVal]) => (
        <div
          key={label}
          className='group flex items-start gap-3 px-3.5 py-2 hover:bg-muted/25'
        >
          <dt className='w-36 shrink-0 font-mono text-[11px] text-muted-foreground break-words'>
            {label}
          </dt>
          <dd className='min-w-0 flex-1 font-mono text-xs break-all text-foreground tabular-nums'>
            {value}
          </dd>
          {copyVal && onCopy && (
            <Button
              size='icon-xs'
              variant='ghost'
              className='size-5 shrink-0 opacity-0 transition-opacity group-hover:opacity-100'
              aria-label={`Copy ${label}`}
              onClick={() => onCopy(copyVal)}
            >
              <Copy className='size-3' />
            </Button>
          )}
        </div>
      ))}
    </dl>
  )
}

function StatusCodeBadge({
  code,
  outcome,
}: {
  code: number | null | undefined
  outcome?: string
}) {
  const isOk =
    code != null
      ? code >= 200 && code < 300
      : outcome === 'succeeded'
  const isWarn = code != null && code >= 400 && code < 500
  const dot = isOk
    ? 'bg-emerald-500'
    : isWarn
      ? 'bg-amber-500'
      : 'bg-destructive'
  return (
    <span className='inline-flex items-center gap-1.5 font-mono'>
      <span className={`size-2 shrink-0 rounded-full ${dot}`} />
      <span>{code ?? '—'}</span>
      {outcome && (
        <span className='text-muted-foreground'>({outcome})</span>
      )}
    </span>
  )
}

function Fields({ values }: { values: [string, ReactNode][] }) {
  return (
    <dl className='grid grid-cols-2 gap-x-5 gap-y-3 text-xs'>
      {values.map(([label, value]) => (
        <div key={label} className='min-w-0'>
          <dt className='text-[11px] text-muted-foreground'>{label}</dt>
          <dd className='mt-0.5 font-mono font-medium break-words tabular-nums'>
            {value}
          </dd>
        </div>
      ))}
    </dl>
  )
}

function DiagnosticDownload({ id, owner }: { id: string; owner: string }) {
  const { t } = useTranslation()
  const controller = useRef<AbortController | null>(null)
  const [pending, setPending] = useState(false)
  useEffect(() => () => controller.current?.abort(), [])
  const download = async () => {
    if (controller.current) return
    const request = new AbortController()
    controller.current = request
    setPending(true)
    try {
      const archive = await observability.exportDiagnostics(id, request.signal)
      if (
        request.signal.aborted ||
        useIdentitySession.getState().session?.id !== owner ||
        !allows('usage.read')
      )
        return
      const url = URL.createObjectURL(archive)
      const anchor = document.createElement('a')
      anchor.href = url
      anchor.download = `diagnostics-${id}.zip`
      document.body.append(anchor)
      anchor.click()
      anchor.remove()
      setTimeout(() => URL.revokeObjectURL(url), 1000)
    } catch {
      if (
        !request.signal.aborted &&
        useIdentitySession.getState().session?.id === owner
      )
        toast.error(t('adminObservability.diagnosticExportFailed'), {
          id: 'usage-diagnostics-export',
        })
    } finally {
      if (controller.current === request) {
        controller.current = null
        if (!request.signal.aborted) setPending(false)
      }
    }
  }
  return (
    <Button
      size='icon'
      variant='ghost'
      className='size-8'
      disabled={pending}
      aria-label={t('adminObservability.exportDiagnostics')}
      title={t('adminObservability.exportDiagnostics')}
      onClick={() => void download()}
    >
      <Download className='size-3.5' />
    </Button>
  )
}

type RequestSummary = Pick<UsageRecord, 'id' | 'errorCode' | 'errorMessage'>

function DetailBody({
  record: r,
  request,
  owner,
}: {
  record: UsageDetail
  request: RequestSummary
  owner: string | undefined
}) {
  const { t, i18n } = useTranslation()
  const tr = (key: string) => t(`usage.${key}`)
  const dash = '—'
  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text)
      toast.success(tr('copied'))
    } catch {
      toast.error(tr('copyFailed'))
    }
  }
  const upstreamAttempt = r.attempts
    .slice()
    .sort((a, b) => b.attemptIndex - a.attemptIndex)[0]
  const startedAt = Date.parse(r.createdAt)
  const requestError = useQuery({
    queryKey: ['admin-observability', owner, 'request-error', request.id],
    queryFn: async ({ signal }) => {
      const errors = await observability.errors(
        new URLSearchParams({
          requestId: request.id,
          startTime: new Date(startedAt).toISOString(),
          endTime: new Date(startedAt + 86_400_000).toISOString(),
          pageSize: '20',
        }),
        signal
      )
      return (
        errors.items.find((item) => item.metadata.source === 'model_request') ??
        null
      )
    },
    enabled:
      !!owner && r.logicalOutcome !== 'succeeded' && Number.isFinite(startedAt),
    retry: false,
  })
  const errorCode =
    upstreamAttempt?.providerErrorCode ??
    upstreamAttempt?.failureClass ??
    request.errorCode ??
    requestError.data?.failureClass
  const errorMessage =
    request.errorMessage ??
    requestError.data?.message ??
    (r.logicalOutcome !== 'succeeded' && r.message !== r.logicalOutcome
      ? r.message
      : null)
  const errorDetails = requestError.data?.errorDetails
  const number = (value: number | null | undefined) =>
    value == null ? dash : new Intl.NumberFormat(i18n.language).format(value)
  const milliseconds = (value: number | null | undefined) =>
    value == null ? dash : `${number(value)} ms`
  const outcomeLabel = (value: string | undefined) =>
    value
      ? t(`adminObservability.outcomes.${value}`, { defaultValue: value })
      : dash

  const clientGeneral: [string, ReactNode, string?][] = [
    ['Request URL', r.route || dash, r.route || undefined],
    ['Protocol', r.protocol || dash, r.protocol || undefined],
    ['HTTP Version', r.httpVersion || dash, r.httpVersion || undefined],
    [
      'Status Code',
      <StatusCodeBadge
        key='client-status'
        code={r.clientStatusCode ?? r.statusCode}
        outcome={outcomeLabel(r.logicalOutcome)}
      />,
    ],
    ['Transport', r.clientTransport || dash, r.clientTransport || undefined],
    ['Request ID', r.requestId || r.id, r.requestId || r.id],
    ['Recorded At', r.createdAtDisplay, r.createdAtDisplay],
  ]

  const clientHeaders: [string, ReactNode, string?][] = [
    ...(r.clientIp ? ([['Remote-Address', r.clientIp, r.clientIp]] as [string, ReactNode, string?][]) : []),
    ...(r.userAgent ? ([['User-Agent', r.userAgent, r.userAgent]] as [string, ReactNode, string?][]) : []),
    [
      'X-Client-User',
      r.userName ?? r.userEmail ?? r.userId ?? dash,
      r.userEmail ?? r.userName ?? r.userId ?? undefined,
    ],
    ...(r.clientApiKeyId
      ? ([['X-API-Key-ID', r.clientApiKeyId, r.clientApiKeyId]] as [string, ReactNode, string?][])
      : []),
    ['X-Routing-Scope', r.routingScope || dash, r.routingScope || undefined],
    ...(r.routingGroupNamesSnapshot.length
      ? ([
          [
            'X-Routing-Groups',
            r.routingGroupNamesSnapshot.join(', '),
            r.routingGroupNamesSnapshot.join(', '),
          ],
        ] as [string, ReactNode, string?][])
      : []),
  ]

  const clientPayload: [string, ReactNode, string?][] = [
    [
      'model',
      r.requestedModel ?? r.model ?? dash,
      r.requestedModel ?? r.model ?? undefined,
    ],
    ['operation', r.kind || dash, r.kind || undefined],
    ...(r.requestKind
      ? ([['request_kind', r.requestKind, r.requestKind]] as [string, ReactNode, string?][])
      : []),
    ...(r.serviceTier
      ? ([['service_tier', r.serviceTier, r.serviceTier]] as [string, ReactNode, string?][])
      : []),
    ...(r.reasoningEffort
      ? ([['reasoning_effort', r.reasoningEffort, r.reasoningEffort]] as [string, ReactNode, string?][])
      : []),
    ...(r.reasoningPreset
      ? ([['reasoning_preset', r.reasoningPreset, r.reasoningPreset]] as [string, ReactNode, string?][])
      : []),
    ...(r.subagentKind
      ? ([['subagent_kind', r.subagentKind, r.subagentKind]] as [string, ReactNode, string?][])
      : []),
    ...(r.compact != null
      ? ([['compact', String(r.compact)]] as [string, ReactNode, string?][])
      : []),
    ...(r.imageGenerationRequested
      ? ([
          [
            'image_generation',
            r.imageGenerationSucceeded === true
              ? 'requested (succeeded)'
              : r.imageGenerationSucceeded === false
                ? 'requested (failed)'
                : 'requested',
          ],
        ] as [string, ReactNode, string?][])
      : []),
  ]

  const clientResponse: [string, ReactNode, string?][] = [
    ...(r.responseId
      ? ([['response_id', r.responseId, r.responseId]] as [string, ReactNode, string?][])
      : []),
    ['ttft / total', `${milliseconds(r.firstTokenLatencyMs)} / ${milliseconds(r.latencyMs)}`],
    [
      'usage.tokens',
      `in ${number(r.tokenDetails.inputTokens)} · out ${number(r.tokenDetails.outputTokens)} · cache ${number(r.tokenDetails.cachedInputTokens)} · total ${number(r.tokenDetails.totalTokens)}`,
    ],
    ...(r.message ? ([['message', r.message, r.message]] as [string, ReactNode, string?][]) : []),
  ]

  const upstreamGeneral: [string, ReactNode, string?][] = [
    ['Provider', providerLabel(r.provider, dash)],
    [
      'Account',
      r.accountName ?? r.accountEmail ?? r.accountId ?? dash,
      r.accountId ?? r.accountEmail ?? r.accountName ?? undefined,
    ],
    ...(r.authenticationKind
      ? ([['Auth-Kind', r.authenticationKind, r.authenticationKind]] as [string, ReactNode, string?][])
      : []),
    [
      'Upstream-Model',
      r.upstreamModel ?? r.model ?? dash,
      r.upstreamModel ?? r.model ?? undefined,
    ],
    [
      'Transport',
      r.upstreamTransport ?? upstreamAttempt?.transport ?? dash,
      r.upstreamTransport ?? upstreamAttempt?.transport ?? undefined,
    ],
    ...(r.websocketPool
      ? ([['WebSocket-Pool', r.websocketPool.kind]] as [string, ReactNode, string?][])
      : []),
    [
      'Status Code',
      <StatusCodeBadge
        key='upstream-status'
        code={r.upstreamStatusCode ?? upstreamAttempt?.statusCode}
        outcome={
          upstreamAttempt ? outcomeLabel(upstreamAttempt.outcome) : undefined
        }
      />,
    ],
  ]

  const upstreamHeaders: [string, ReactNode, string?][] = [
    ...(r.upstreamRequestId
      ? ([['x-request-id', r.upstreamRequestId, r.upstreamRequestId]] as [string, ReactNode, string?][])
      : []),
    ...(r.responseId
      ? ([['x-response-id', r.responseId, r.responseId]] as [string, ReactNode, string?][])
      : []),
    ['attempt-count', number(r.attemptCount)],
    ...(upstreamAttempt?.sendState
      ? ([['send-state', upstreamAttempt.sendState]] as [string, ReactNode, string?][])
      : []),
  ]
  if (errorCode) upstreamHeaders.push(['error-code', errorCode, errorCode])
  if (errorMessage)
    upstreamHeaders.push(['error-message', errorMessage, errorMessage])
  if (errorDetails)
    upstreamHeaders.push([
      'error-details',
      <span className='whitespace-pre-wrap'>{errorDetails}</span>,
      errorDetails,
    ])

  const upstreamTimingRows: [string, ReactNode, string?][] = [
    ...(r.latencyDetails.wsConnectMs !== undefined
      ? ([['connect', milliseconds(r.latencyDetails.wsConnectMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.upstreamHeadersMs !== undefined
      ? ([['headers', milliseconds(r.latencyDetails.upstreamHeadersMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.firstEventMs !== undefined
      ? ([['first-event', milliseconds(r.latencyDetails.firstEventMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.openaiProcessingMs !== undefined
      ? ([['provider-processing', milliseconds(r.latencyDetails.openaiProcessingMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.upstreamResponseMs !== undefined
      ? ([['upstream-response', milliseconds(r.latencyDetails.upstreamResponseMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.upstreamApiOverheadMs !== undefined
      ? ([['api-overhead', milliseconds(r.latencyDetails.upstreamApiOverheadMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.upstreamEngineMs !== undefined
      ? ([['engine', milliseconds(r.latencyDetails.upstreamEngineMs)]] as [string, ReactNode, string?][])
      : []),
  ]

  const metadataEntries = Object.entries(r.metadata ?? {})
  const totalMs = r.latencyMs && r.latencyMs > 0 ? r.latencyMs : 0

  return (
    <Tabs defaultValue='trace' className='flex min-h-0 flex-1 flex-col gap-0'>
      <div className='shrink-0 border-b px-5 py-3'>
        <TabsList className='grid w-full grid-cols-3'>
          <TabsTrigger value='trace' className='px-2 text-xs'>
            {tr('trace')}
          </TabsTrigger>
          <TabsTrigger value='client' className='px-2 text-xs'>
            {tr('client')}
          </TabsTrigger>
          <TabsTrigger value='upstream' className='px-2 text-xs'>
            {tr('upstream')}
          </TabsTrigger>
        </TabsList>
      </div>
      <div className='min-h-0 flex-1 overflow-y-auto overscroll-contain p-5'>
        <TabsContent value='trace' className='m-0 space-y-5'>
          <section className='rounded-lg border p-4'>
            <Fields
              values={[
                [tr('user'), r.userName ?? r.userEmail ?? r.userId ?? dash],
                [tr('time'), r.createdAtDisplay],
                [tr('group'), r.routingGroupNamesSnapshot.join(', ') || dash],
                [tr('provider'), providerLabel(r.provider, dash)],
              ]}
            />
          </section>
          <section className='space-y-3 rounded-lg border p-4'>
            <div className='flex items-center justify-between gap-2'>
              <h3 className='text-xs font-semibold'>{tr('latencyBreakdown')}</h3>
              <span className='font-mono text-xs text-muted-foreground tabular-nums'>
                TTFT {milliseconds(r.firstTokenLatencyMs)} · 总计{' '}
                {milliseconds(r.latencyMs)}
              </span>
            </div>
            <div className='space-y-2'>
              {latencyMetrics.map((key) => {
                const value = r.latencyDetails[key]
                if (value === undefined) return null
                const widthPct =
                  totalMs > 0
                    ? Math.min(100, Math.max(3, (value / totalMs) * 100))
                    : 0
                return (
                  <div
                    key={key}
                    className='grid grid-cols-[120px_1fr_64px] items-center gap-2 text-xs'
                  >
                    <span className='truncate text-muted-foreground'>
                      {t(`adminObservability.latencyMetrics.${key}`)}
                    </span>
                    <div className='h-2 overflow-hidden rounded-full bg-muted'>
                      <div
                        className='h-full rounded-full bg-primary/75'
                        style={{ width: `${widthPct}%` }}
                      />
                    </div>
                    <span className='text-right font-mono tabular-nums'>
                      {milliseconds(value)}
                    </span>
                  </div>
                )
              })}
            </div>
            {(r.latencyDetails.capacityUsedSlots !== undefined ||
              r.latencyDetails.capacityTotalSlots !== undefined) && (
              <div className='border-t pt-3'>
                <Fields
                  values={[
                    [
                      t('adminObservability.slotsUsed'),
                      number(r.latencyDetails.capacityUsedSlots),
                    ],
                    [
                      t('adminObservability.slotsTotal'),
                      number(r.latencyDetails.capacityTotalSlots),
                    ],
                  ]}
                />
              </div>
            )}
          </section>
          <section className='space-y-3'>
            <h3 className='text-xs font-semibold'>
              {tr('attempts')}{' '}
              <span className='ml-1 font-mono text-muted-foreground'>
                ({number(r.attemptCount)})
              </span>
            </h3>
            {!r.attemptsComplete && (
              <p role='status' className='text-xs text-muted-foreground'>
                {t('adminObservability.attemptsIncomplete')}
              </p>
            )}
            {r.attempts.map((attempt) => (
              <section
                key={attempt.id}
                className='space-y-3 rounded-lg border p-3.5'
              >
                <div className='flex items-center justify-between gap-2'>
                  <h4 className='font-mono text-xs font-semibold'>
                    #{attempt.attemptIndex} · {providerLabel(attempt.provider)}
                  </h4>
                  <StatusCodeBadge
                    code={attempt.statusCode}
                    outcome={outcomeLabel(attempt.outcome)}
                  />
                </div>
                <Fields
                  values={[
                    [t('adminObservability.sendState'), attempt.sendState],
                    [
                      tr('account'),
                      attempt.accountName ?? attempt.accountId ?? dash,
                    ],
                    [tr('model'), attempt.model ?? dash],
                    [tr('transport'), attempt.transport],
                    [
                      tr('duration'),
                      attempt.latencyMs === null
                        ? dash
                        : `${number(attempt.latencyMs)} ms`,
                    ],
                    [
                      tr('error'),
                      attempt.providerErrorCode ??
                        attempt.failureClass ??
                        dash,
                    ],
                    [tr('input'), number(attempt.inputTokens)],
                    [tr('output'), number(attempt.outputTokens)],
                    [tr('cacheRead'), number(attempt.cachedInputTokens)],
                    [t('dashboard.totalTokens'), number(attempt.totalTokens)],
                    [
                      tr('cost'),
                      attempt.estimatedCostAmount === null
                        ? dash
                        : attempt.estimatedCostCurrency === 'USD'
                          ? formatUsd(
                              attempt.estimatedCostAmount,
                              i18n.language
                            )
                          : `${attempt.estimatedCostCurrency ?? ''} ${attempt.estimatedCostAmount}`,
                    ],
                    [
                      t('adminObservability.costStatus'),
                      attempt.costEstimateStatus,
                    ],
                  ]}
                />
              </section>
            ))}
            {!r.attempts.length && (
              <p className='text-xs text-muted-foreground'>{tr('empty')}</p>
            )}
          </section>
        </TabsContent>

        <TabsContent value='client' className='m-0 space-y-3.5'>
          <NetworkSection title='常规 (General)' count={clientGeneral.length}>
            <KeyValueList rows={clientGeneral} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          <NetworkSection
            title='请求标头与客户端 (Request Headers)'
            count={clientHeaders.length}
          >
            <KeyValueList rows={clientHeaders} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          <NetworkSection
            title='请求载荷参数 (Payload)'
            count={clientPayload.length}
          >
            <KeyValueList rows={clientPayload} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          <NetworkSection
            title='响应摘要 (Response)'
            count={clientResponse.length}
          >
            <KeyValueList rows={clientResponse} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
        </TabsContent>

        <TabsContent value='upstream' className='m-0 space-y-3.5'>
          <NetworkSection title='常规 (General)' count={upstreamGeneral.length}>
            <KeyValueList rows={upstreamGeneral} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          <NetworkSection
            title='上游标头与标识 (Upstream Headers)'
            count={upstreamHeaders.length}
          >
            <KeyValueList rows={upstreamHeaders} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          {upstreamTimingRows.length > 0 && (
            <NetworkSection
              title='上游耗时明细 (Timing)'
              count={upstreamTimingRows.length}
            >
              <KeyValueList rows={upstreamTimingRows} />
            </NetworkSection>
          )}
          <NetworkSection
            title='解析元数据 (Parsed Payload / Metadata)'
            count={metadataEntries.length}
            defaultOpen={metadataEntries.length > 0}
          >
            {metadataEntries.length > 0 ? (
              <div className='relative p-3'>
                <Button
                  size='xs'
                  variant='outline'
                  className='absolute top-5 right-5 h-6 gap-1 px-2 text-[11px]'
                  onClick={() => void copyText(JSON.stringify(r.metadata, null, 2))}
                >
                  <Copy className='size-3' />
                  复制
                </Button>
                <pre className='max-h-72 overflow-auto rounded-md bg-muted/40 p-3 font-mono text-[11px] leading-relaxed break-all whitespace-pre-wrap'>
                  {JSON.stringify(r.metadata, null, 2)}
                </pre>
              </div>
            ) : (
              <p className='px-3.5 py-4 text-xs text-muted-foreground'>
                无附加元数据
              </p>
            )}
          </NetworkSection>
        </TabsContent>
      </div>
    </Tabs>
  )
}

export function RequestDetail({
  request,
  owner,
  canRead,
  onClose,
  returnFocus,
}: {
  request: RequestSummary | null
  owner: string | undefined
  canRead: boolean
  onClose: () => void
  returnFocus: RefObject<HTMLButtonElement | null>
}) {
  const { t } = useTranslation()
  const id = request?.id ?? null
  const detail = useQuery({
    queryKey: ['admin-observability', owner, 'detail', id],
    queryFn: ({ signal }) => observability.detail(id!, signal),
    enabled: canRead && !!owner && !!id,
    retry: false,
  })
  return (
    <Sheet
      open={id !== null && canRead}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <SheetContent
        className='flex w-full flex-col gap-0 sm:max-w-[660px]'
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          if (returnFocus.current?.isConnected) returnFocus.current.focus()
        }}
      >
        <SheetHeader className='shrink-0 border-b px-5 py-4'>
          <SheetTitle>{t('usage.detail')}</SheetTitle>
          <SheetDescription className='sr-only'>
            {t('adminObservability.detailDescription')}
          </SheetDescription>
          <div className='flex items-center justify-between gap-2'>
            <span className='min-w-0 truncate font-mono text-xs text-muted-foreground'>
              {id}
            </span>
            <div className='flex shrink-0 items-center'>
              {id && owner && canRead && (
                <DiagnosticDownload
                  key={`${owner}:${id}`}
                  id={id}
                  owner={owner}
                />
              )}
              <Button
                size='icon'
                variant='ghost'
                className='size-8'
                aria-label={t('usage.copyId')}
                onClick={async () => {
                  if (!id) return
                  try {
                    await navigator.clipboard.writeText(id)
                    if (useIdentitySession.getState().session?.id === owner)
                      toast.success(t('usage.copied'))
                  } catch {
                    if (useIdentitySession.getState().session?.id === owner)
                      toast.error(t('usage.copyFailed'))
                  }
                }}
              >
                <Copy className='size-3.5' />
              </Button>
            </div>
          </div>
          {detail.data && (
            <div className='flex flex-wrap items-center gap-2 text-xs'>
              <Badge
                variant={
                  detail.data.logicalOutcome === 'succeeded'
                    ? 'success'
                    : 'destructive'
                }
              >
                {t(
                  `adminObservability.outcomes.${detail.data.logicalOutcome}`,
                  { defaultValue: detail.data.logicalOutcome }
                )}
              </Badge>
              <span className='font-mono'>
                {detail.data.model ?? '—'}
              </span>
              <span className='text-muted-foreground'>·</span>
              <span className='font-mono tabular-nums'>
                {detail.data.latencyMs === null
                  ? '—'
                  : `${detail.data.latencyMs}ms`}
              </span>
            </div>
          )}
        </SheetHeader>
        {detail.isError ? (
          <>
            <RequestErrorToast
              message={detail.error.message}
              retry={() => void detail.refetch()}
            />
            <QueryState error={detail.error} retry={detail.refetch} />
          </>
        ) : detail.data && request && canRead ? (
          <DetailBody
            key={detail.data.id}
            record={detail.data}
            request={request}
            owner={owner}
          />
        ) : (
          <p role='status' className='p-5 text-sm'>
            {t('adminObservability.loading')}
          </p>
        )}
      </SheetContent>
    </Sheet>
  )
}
