import { useTranslation } from 'react-i18next'
import type { GeminiModelDecision, GeminiQuotaObservation } from '@/api/upstream-accounts'

export function GeminiObservation({
  observation,
  catalogObservedAt,
  formatDate,
}: {
  observation: GeminiQuotaObservation
  catalogObservedAt: string | null
  formatDate: (value: string | null) => string
}) {
  const { t } = useTranslation()
  const {
    planObservation: plan,
    planRefreshFailed,
    catalogObservation: catalog,
    catalogFailure: failure,
  } = observation
  const confirmedAt = catalog?.observedAt ?? catalogObservedAt
  return (
    <section
      className='min-w-0 space-y-3 rounded-lg border p-3'
      aria-label={t('upstreamAccounts.geminiObservation')}
    >
      <h3 className='text-sm font-semibold'>
        {t('upstreamAccounts.geminiObservation')}
      </h3>
      {planRefreshFailed ? (
        <p role='status' className='text-sm text-muted-foreground'>
          {t(
            plan
              ? 'upstreamAccounts.geminiPlanStale'
              : 'upstreamAccounts.geminiPlanFailed'
          )}
        </p>
      ) : (
        !plan && (
          <p className='text-sm text-muted-foreground'>
            {t('upstreamAccounts.geminiPlanUnknown')}
          </p>
        )
      )}
      {plan && (
        <dl className='grid gap-3 text-sm sm:grid-cols-3'>
          {([
            ['geminiPaidTier', plan.paidTier],
            ['geminiCurrentTier', plan.currentTier],
            ['geminiPlanObserved', formatDate(plan.observedAt)],
          ] as const).map(([key, value]) => (
            <div key={key}>
              <dt className='text-xs text-muted-foreground'>
                {t(`upstreamAccounts.${key}`)}
              </dt>
              <dd className='mt-1 break-words'>
                {value ?? t('upstreamAccounts.unknown')}
              </dd>
            </div>
          ))}
        </dl>
      )}
      {failure && (
        <p role='status' className='text-sm'>
          {t(catalog ? 'upstreamAccounts.geminiCatalogStale' : 'upstreamAccounts.geminiCatalogFailed')}{' '}
          {t(`upstreamAccounts.geminiReason.${failure.reason}`, { defaultValue: failure.reason })}
          {failure.httpStatus && ` (HTTP ${failure.httpStatus})`} · {formatDate(failure.attemptedAt)}
          {failure.source && (
            <span className='block break-all text-xs text-muted-foreground'>
              {t('upstreamAccounts.geminiCatalogSource')} {failure.channel} · {failure.source}
            </span>
          )}
          <CatalogReferences record={failure} />
        </p>
      )}
      {catalog ? (
        <div className='space-y-2'>
          {confirmedAt && (
            <p className='text-xs text-muted-foreground'>
              {t('upstreamAccounts.geminiCatalogObserved')}{' '}
              {formatDate(confirmedAt)}
            </p>
          )}
          {(catalog.observationId || catalog.source || catalog.channel || catalog.projectReference || catalog.credentialRevision != null) && (
            <p className='text-xs break-all text-muted-foreground'>
              {t('upstreamAccounts.geminiCatalogSource')} {catalog.channel} · {catalog.source}
              {catalog.httpStatus && ` · HTTP ${catalog.httpStatus}`}
              <CatalogReferences record={catalog} />
            </p>
          )}
          {!!catalog.unrecognizedFields?.length && (
            <p className='text-sm break-all'>
              {t('upstreamAccounts.geminiUnknownFields')} {catalog.unrecognizedFields.join(', ')}
            </p>
          )}
          {!!catalog.decisions?.length && (
            <details className='rounded-md border px-3 py-2 text-sm'>
              <summary className='cursor-pointer font-medium'>
                {t('upstreamAccounts.geminiDecisions', { count: catalog.decisions.length })}
              </summary>
              <ul className='mt-2 divide-y'>
                {catalog.decisions.map((row) => <Decision key={row.id} row={row} />)}
              </ul>
            </details>
          )}
          {([
            ['geminiDiscovered', catalog.discoveredModelIds],
            ['geminiSelectable', catalog.selectableModelIds],
          ] as const).map(([key, ids]) => (
            <details
              key={key}
              className='rounded-md bg-muted/40 px-3 py-2 text-sm'
            >
              <summary className='cursor-pointer'>
                {t(`upstreamAccounts.${key}`, { count: ids.length })}
              </summary>
              {ids.length ? (
                <ul className='mt-2 max-h-44 space-y-1 overflow-y-auto'>
                  {ids.map((id) => (
                    <li key={id} className='font-mono text-xs break-all'>
                      {id}
                    </li>
                  ))}
                </ul>
              ) : (
                <p className='mt-2 text-xs text-muted-foreground'>
                  {t('upstreamAccounts.geminiEmptyCatalog')}
                </p>
              )}
            </details>
          ))}
        </div>
      ) : !failure && (
        <p className='text-sm text-muted-foreground'>
          {t('upstreamAccounts.geminiCatalogUnknown')}
        </p>
      )}
    </section>
  )
}

function Decision({ row }: { row: GeminiModelDecision }) {
  const { t } = useTranslation()
  const facts = [
    ['geminiEvidence', row.sources.join(', ')],
    ['geminiOperations', row.operations.map((op) => t(`upstreamAccounts.geminiOperation.${op}`, { defaultValue: op })).join(', ')],
    ['geminiThinkingLevel', row.thinkingLevel],
    ['geminiPricingParent', row.pricingParent],
    ['geminiQuotaGroup', row.quotaGroup],
    ['geminiTierCandidates', row.tieredCandidates.join(', ')],
    ['geminiSortGroup', row.sortLabels.join(', ')],
    ['geminiSortPosition', row.sortOrder == null ? null : String(row.sortOrder + 1)],
  ] as const
  return (
    <li className='space-y-1.5 py-2.5'>
      <div className='flex flex-wrap items-baseline gap-x-2'>
        <code className='break-all'>{row.id}</code>
        {row.displayName && row.displayName !== row.id && (
          <span className='text-xs break-words text-muted-foreground'>{row.displayName}</span>
        )}
      </div>
      <p>{t(`upstreamAccounts.geminiReason.${row.reason}`, { defaultValue: row.reason })}</p>
      <dl className='grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs'>
        {facts.filter(([, value]) => value).map(([key, value]) => (
          <div key={key} className='col-span-2 grid grid-cols-subgrid'>
            <dt className='text-muted-foreground'>{t(`upstreamAccounts.${key}`)}</dt>
            <dd className='break-all'>{value}</dd>
          </div>
        ))}
      </dl>
    </li>
  )
}

function CatalogReferences({ record }: {
  record: Pick<NonNullable<GeminiQuotaObservation['catalogObservation']>,
    'observationId' | 'credentialRevision' | 'projectReference'>
}) {
  const { t } = useTranslation()
  return (
    <span className='break-all text-xs'>
      {record.observationId && (
        <><br />{t('upstreamAccounts.geminiObservationId')} <code>{record.observationId}</code></>
      )}
      {record.projectReference && (
        <><br />{t('upstreamAccounts.geminiProjectReference')} <code>{record.projectReference}</code></>
      )}
      {record.credentialRevision != null && (
        <><br />{t('upstreamAccounts.geminiCredentialRevision')} {record.credentialRevision}</>
      )}
    </span>
  )
}
