import { observability, type UsageRecord } from '@/api/observability'
import { downloadCsv } from '@/lib/csv'
import { accountProviderLabel as providerLabel } from '@/lib/upstream-platforms'
import { allows, useIdentitySession } from '@/stores/identity-session'

export async function exportUsageRecords({
  params,
  owner,
  signal,
  t,
}: {
  params: URLSearchParams
  owner: string
  signal: AbortSignal
  t: (key: string) => string
}) {
  const tr = (key: string) => t('usage.' + key)
  const ownsSession = () =>
    useIdentitySession.getState().session?.id === owner && allows('usage.read')
  const limit = 10_000
  const pageSize = 100
  const exportParams = new URLSearchParams(params)
  exportParams.set('pageSize', String(pageSize))
  const rows: UsageRecord[] = []
  for (let page = 1; page <= limit / pageSize; page++) {
    signal.throwIfAborted()
    if (!ownsSession()) return
    exportParams.set('currentPage', String(page))
    const result = await observability.records(exportParams, signal)
    signal.throwIfAborted()
    if (!ownsSession()) return
    if (result.total > limit) throw new Error(t('usage.exportTooLarge'))
    rows.push(...result.items)
    if (rows.length >= result.total || !result.items.length) break
  }
  downloadCsv('usage.csv', [
    [
      'ID',
      tr('user'),
      tr('userEmail'),
      tr('group'),
      tr('credential'),
      tr('provider'),
      tr('account'),
      tr('model'),
      t('adminObservability.requestedModel'),
      t('adminObservability.upstreamModel'),
      tr('endpoint'),
      tr('status'),
      tr('errorCode'),
      tr('error'),
      tr('input'),
      tr('output'),
      tr('cacheRead'),
      tr('cacheWrite'),
      t('adminObservability.reasoningTokens'),
      tr('imageInput'),
      tr('imageOutput'),
      t('dashboard.totalTokens'),
      tr('charge'),
      tr('pendingCharge'),
      tr('cost'),
      tr('settlement'),
      tr('billingMode'),
      tr('firstToken'),
      tr('duration'),
      tr('time'),
    ],
    ...rows.map((r) => [
      r.id,
      r.userName ?? '',
      r.userEmail ?? '',
      r.routingGroupNamesSnapshot.join(' / '),
      r.clientApiKeyName ?? '',
      providerLabel(r.provider),
      r.accountName ?? r.accountId ?? '',
      r.model ?? '',
      r.requestedModel ?? '',
      r.upstreamModel ?? '',
      r.route,
      r.logicalOutcome,
      r.errorCode ?? '',
      r.errorMessage ?? '',
      r.tokenDetails.inputTokens,
      r.tokenDetails.outputTokens,
      r.tokenDetails.cachedInputTokens,
      r.tokenDetails.cacheWriteInputTokens,
      r.tokenDetails.reasoningOutputTokens,
      r.tokenDetails.imageInputTokens,
      r.tokenDetails.imageOutputTokens,
      r.tokenDetails.totalTokens,
      r.retailChargeUsd,
      r.pendingChargeUsd,
      r.billing?.totalAmountDisplay ?? '',
      r.retailState ?? '',
      r.fundingSource ?? '',
      r.firstTokenLatencyMs,
      r.latencyMs,
      r.createdAt,
    ]),
  ])
}
