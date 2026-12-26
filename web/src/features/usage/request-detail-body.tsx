import { useState, type ReactNode } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ChevronDown, Copy } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { observability, type UsageDetail, type UsageRecord } from '@/api/observability'
import { accountProviderLabel as providerLabel } from '@/lib/upstream-platforms'
import { formatUsd } from '@/lib/usd'
import { Button } from '@/components/ui/button'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'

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
  const { t } = useTranslation()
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
              className='size-5 shrink-0 transition-opacity pointer-fine:opacity-0 pointer-fine:group-hover:opacity-100 focus-visible:opacity-100'
              aria-label={t('usage.requestFields.copy', { label })}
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
  const { t } = useTranslation()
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
        <span className='text-muted-foreground'>({t(`adminObservability.outcomes.${outcome}`, { defaultValue: outcome })})</span>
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

type RequestSummary = Pick<UsageRecord, 'id' | 'errorCode' | 'errorMessage'>

export function RequestDetailBody({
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
  const clientGeneral: [string, ReactNode, string?][] = [
    [t('usage.requestFields.requestUrl'), r.route || dash, r.route || undefined],
    [t('usage.requestFields.protocol'), r.protocol || dash, r.protocol || undefined],
    [t('usage.requestFields.httpVersion'), r.httpVersion || dash, r.httpVersion || undefined],
    [
      t('usage.requestFields.statusCode'),
      <StatusCodeBadge
        key='client-status'
        code={r.clientStatusCode ?? r.statusCode}
        outcome={r.logicalOutcome}
      />,
    ],
    [t('usage.transport'), r.clientTransport || dash, r.clientTransport || undefined],
    ...(r.requestHost ? ([[t('liveUsage.host'), r.requestHost, r.requestHost]] as [string, ReactNode, string?][]) : []),
    [t('liveUsage.requestId'), r.requestId || r.id, r.requestId || r.id],
    [t('usage.requestFields.recordedAt'), r.createdAtDisplay, r.createdAtDisplay],
  ]

  const clientHeaders: [string, ReactNode, string?][] = [
    ...(r.clientIp ? ([[t('usage.requestFields.remoteAddress'), r.clientIp, r.clientIp]] as [string, ReactNode, string?][]) : []),
    ...(r.userAgent ? ([[t('liveUsage.user_agent'), r.userAgent, r.userAgent]] as [string, ReactNode, string?][]) : []),
    [
      t('usage.user'),
      r.userName ?? r.userEmail ?? r.userId ?? dash,
      r.userEmail ?? r.userName ?? r.userId ?? undefined,
    ],
    ...(r.clientApiKeyId
      ? ([[t('usage.requestFields.apiKeyId'), r.clientApiKeyId, r.clientApiKeyId]] as [string, ReactNode, string?][])
      : []),
    [t('usage.requestFields.routingScope'), r.routingScope || dash, r.routingScope || undefined],
    ...(r.routingGroupNamesSnapshot.length
      ? ([
          [
            t('usage.requestFields.routingGroups'),
            r.routingGroupNamesSnapshot.join(', '),
            r.routingGroupNamesSnapshot.join(', '),
          ],
        ] as [string, ReactNode, string?][])
      : []),
  ]

  const clientPayload: [string, ReactNode, string?][] = [
    [
      t('usage.model'),
      r.requestedModel ?? r.model ?? dash,
      r.requestedModel ?? r.model ?? undefined,
    ],
    [t('liveUsage.operation'), r.kind || dash, r.kind || undefined],
    ...(r.requestKind
      ? ([[t('usage.requestFields.requestKind'), r.requestKind, r.requestKind]] as [string, ReactNode, string?][])
      : []),
    ...(r.serviceTier
      ? ([[t('usage.requestFields.serviceTier'), r.serviceTier, r.serviceTier]] as [string, ReactNode, string?][])
      : []),
    ...(r.reasoningEffort
      ? ([[t('liveUsage.reasoning_effort'), r.reasoningEffort, r.reasoningEffort]] as [string, ReactNode, string?][])
      : []),
    ...(r.reasoningPreset
      ? ([[t('usage.requestFields.reasoningPreset'), r.reasoningPreset, r.reasoningPreset]] as [string, ReactNode, string?][])
      : []),
    ...(r.subagentKind
      ? ([[t('usage.requestFields.subagentKind'), r.subagentKind, r.subagentKind]] as [string, ReactNode, string?][])
      : []),
    ...(r.compact != null
      ? ([[t('usage.requestFields.compact'), String(r.compact)]] as [string, ReactNode, string?][])
      : []),
    ...(r.imageGenerationRequested
      ? ([
          [
            t('usage.requestFields.imageGeneration'),
            r.imageGenerationSucceeded === true
              ? t('usage.requestFields.imageSucceeded')
              : r.imageGenerationSucceeded === false
                ? t('usage.requestFields.imageFailed')
                : t('usage.requestFields.imageRequested'),
          ],
        ] as [string, ReactNode, string?][])
      : []),
  ]

  const clientResponse: [string, ReactNode, string?][] = [
    ...(r.responseId
      ? ([[t('usage.requestFields.responseId'), r.responseId, r.responseId]] as [string, ReactNode, string?][])
      : []),
    [t('usage.requestFields.ttftTotal'), `${milliseconds(r.firstTokenLatencyMs)} / ${milliseconds(r.latencyMs)}`],
    [
      t('liveUsage.tokens'),
      t('usage.requestFields.tokenSummary', {
        input: number(r.tokenDetails.inputTokens),
        output: number(r.tokenDetails.outputTokens),
        cache: number(r.tokenDetails.cachedInputTokens),
        total: number(r.tokenDetails.totalTokens),
      }),
    ],
    ...(r.message ? ([[t('usage.requestFields.message'), r.message, r.message]] as [string, ReactNode, string?][]) : []),
  ]

  const upstreamGeneral: [string, ReactNode, string?][] = [
    [t('usage.provider'), providerLabel(r.provider, dash)],
    [
      t('usage.account'),
      r.accountName ?? r.accountEmail ?? r.accountId ?? dash,
      r.accountId ?? r.accountEmail ?? r.accountName ?? undefined,
    ],
    ...(r.authenticationKind
      ? ([[t('usage.requestFields.authKind'), r.authenticationKind, r.authenticationKind]] as [string, ReactNode, string?][])
      : []),
    [
      t('adminObservability.upstreamModel'),
      r.upstreamModel ?? r.model ?? dash,
      r.upstreamModel ?? r.model ?? undefined,
    ],
    [
      t('usage.transport'),
      r.upstreamTransport ?? upstreamAttempt?.transport ?? dash,
      r.upstreamTransport ?? upstreamAttempt?.transport ?? undefined,
    ],
    ...(r.websocketPool
      ? ([[t('usage.requestFields.websocketPool'), r.websocketPool.kind]] as [string, ReactNode, string?][])
      : []),
    [
      t('usage.requestFields.statusCode'),
      <StatusCodeBadge
        key='upstream-status'
        code={r.upstreamStatusCode ?? upstreamAttempt?.statusCode}
        outcome={
          upstreamAttempt?.outcome
        }
      />,
    ],
  ]

  const upstreamHeaders: [string, ReactNode, string?][] = [
    ...(r.upstreamRequestId
      ? ([[t('usage.requestFields.upstreamRequestId'), r.upstreamRequestId, r.upstreamRequestId]] as [string, ReactNode, string?][])
      : []),
    ...(r.responseId
      ? ([[t('usage.requestFields.responseId'), r.responseId, r.responseId]] as [string, ReactNode, string?][])
      : []),
    [t('usage.attempts'), number(r.attemptCount)],
    ...(upstreamAttempt?.sendState
      ? ([[t('adminObservability.sendState'), upstreamAttempt.sendState]] as [string, ReactNode, string?][])
      : []),
  ]
  if (errorCode) upstreamHeaders.push([t('usage.errorCode'), errorCode, errorCode])
  if (errorMessage)
    upstreamHeaders.push([t('usage.error'), errorMessage, errorMessage])
  if (errorDetails)
    upstreamHeaders.push([
      t('usage.errorDetails'),
      <span className='whitespace-pre-wrap'>{errorDetails}</span>,
      errorDetails,
    ])

  const upstreamTimingRows: [string, ReactNode, string?][] = [
    ...(r.latencyDetails.wsConnectMs !== undefined
      ? ([[t('adminObservability.latencyMetrics.wsConnectMs'), milliseconds(r.latencyDetails.wsConnectMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.upstreamHeadersMs !== undefined
      ? ([[t('adminObservability.latencyMetrics.upstreamHeadersMs'), milliseconds(r.latencyDetails.upstreamHeadersMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.firstEventMs !== undefined
      ? ([[t('adminObservability.latencyMetrics.firstEventMs'), milliseconds(r.latencyDetails.firstEventMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.openaiProcessingMs !== undefined
      ? ([[t('adminObservability.latencyMetrics.openaiProcessingMs'), milliseconds(r.latencyDetails.openaiProcessingMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.upstreamResponseMs !== undefined
      ? ([[t('adminObservability.latencyMetrics.upstreamResponseMs'), milliseconds(r.latencyDetails.upstreamResponseMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.upstreamApiOverheadMs !== undefined
      ? ([[t('adminObservability.latencyMetrics.upstreamApiOverheadMs'), milliseconds(r.latencyDetails.upstreamApiOverheadMs)]] as [string, ReactNode, string?][])
      : []),
    ...(r.latencyDetails.upstreamEngineMs !== undefined
      ? ([[t('adminObservability.latencyMetrics.upstreamEngineMs'), milliseconds(r.latencyDetails.upstreamEngineMs)]] as [string, ReactNode, string?][])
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
                TTFT {milliseconds(r.firstTokenLatencyMs)} · {t('liveUsage.durationShort')}{' '}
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
                    outcome={attempt.outcome}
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
          <NetworkSection title={t('usage.insights.general')} count={clientGeneral.length}>
            <KeyValueList rows={clientGeneral} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          <NetworkSection
            title={t('usage.insights.headers')}
            count={clientHeaders.length}
          >
            <KeyValueList rows={clientHeaders} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          <NetworkSection
            title={t('usage.insights.payload')}
            count={clientPayload.length}
          >
            <KeyValueList rows={clientPayload} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          <NetworkSection
            title={t('usage.insights.response')}
            count={clientResponse.length}
          >
            <KeyValueList rows={clientResponse} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
        </TabsContent>

        <TabsContent value='upstream' className='m-0 space-y-3.5'>
          <NetworkSection title={t('usage.insights.general')} count={upstreamGeneral.length}>
            <KeyValueList rows={upstreamGeneral} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          <NetworkSection
            title={t('usage.insights.upstreamHeaders')}
            count={upstreamHeaders.length}
          >
            <KeyValueList rows={upstreamHeaders} onCopy={(v) => void copyText(v)} />
          </NetworkSection>
          {upstreamTimingRows.length > 0 && (
            <NetworkSection
              title={t('usage.insights.timing')}
              count={upstreamTimingRows.length}
            >
              <KeyValueList rows={upstreamTimingRows} />
            </NetworkSection>
          )}
          <NetworkSection
            title={t('usage.insights.metadata')}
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
                  {t('common.copy')}
                </Button>
                <pre className='max-h-72 overflow-auto rounded-md bg-muted/40 p-3 font-mono text-[11px] leading-relaxed break-all whitespace-pre-wrap'>
                  {JSON.stringify(r.metadata, null, 2)}
                </pre>
              </div>
            ) : (
              <p className='px-3.5 py-4 text-xs text-muted-foreground'>
                {t('usage.insights.emptyMetadata')}
              </p>
            )}
          </NetworkSection>
        </TabsContent>
      </div>
    </Tabs>
  )
}
