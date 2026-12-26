import { useTranslation } from 'react-i18next'
import { type UpstreamAccount } from '@/api/upstream-accounts'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { TokenCount } from '@/components/token-count'
import { QuotaSummary, QuotaWindows, AccountCost, AccountStatus } from './presentation'
import { useAccountFormat } from './details-format'

export function Usage({ account }: { account: UpstreamAccount }) {
  const { t } = useTranslation()
  const f = useAccountFormat()
  const rows = account.usage.models
  const usd = account.usage.costs.find(
    (cost) => cost.currency.toLocaleUpperCase('en-US') === 'USD'
  )
  const tokens = [
    ['input', account.usage.inputTokens],
    ['output', account.usage.outputTokens],
    ['cacheWrite', account.usage.cacheWriteInputTokens],
    ['reasoning', account.usage.reasoningOutputTokens],
    ['read', account.usage.cachedInputTokens],
    ['imageInput', account.usage.imageInputTokens],
    ['imageOutput', account.usage.imageOutputTokens],
  ] as const
  return (
    <div className='space-y-4'>
      <div className='grid gap-4 border-b pb-4 sm:grid-cols-[1fr_auto]'>
        <QuotaSummary account={account} horizontal />
        <div className='text-sm'>
          <span className='mr-2 text-muted-foreground'>
            {t('accounts.concurrency')}
          </span>
          <span className='tabular-nums'>
            {f.number(account.capacity.usedSlots)} /{' '}
            {account.capacity.totalSlots === null
              ? t('upstreamAccounts.unlimited')
              : f.number(account.capacity.totalSlots)}
          </span>
        </div>
      </div>
      <AccountStatus account={account} />
      <dl className='grid grid-cols-2 gap-3 text-sm sm:grid-cols-3'>
        {([
          ['imageRequests', account.usage.imageRequestCount],
          ['imageFailures', account.usage.imageRequestFailedCount],
          ['partialCosts', account.usage.partialCostCount],
        ] as const).map(([key, value]) => (
          <div key={key}>
            <dt className='text-xs text-muted-foreground'>{t(`accounts.${key}`)}</dt>
            <dd className='tabular-nums'>{f.number(value)}</dd>
          </div>
        ))}
      </dl>
      {account.quota.windows.length > 0 && (
        <QuotaWindows account={account} columns />
      )}
      <div>
        <section className='space-y-3'>
          {/* ai-design-check-ignore-next-line use-shared-looks -- Existing shadcn-admin semantic heading; this project has no Heading component. */}
          <h3 className='text-sm font-semibold'>
            {t('accounts.tokenStructure')}
          </h3>
          <div className='grid grid-cols-2 gap-2 sm:grid-cols-6'>
            {tokens.map(([key, value]) => (
              <div
                key={key}
                className='min-w-0 rounded-lg bg-muted/40 px-3 py-2'
              >
                <div className='text-xs text-muted-foreground'>
                  {t(`accounts.${key}`)}
                </div>
                <div className='mt-1 text-base font-semibold break-words tabular-nums'>
                  <TokenCount
                    value={
                      value ?? (account.usage.requestCount === 0 ? 0 : null)
                    }
                  />
                </div>
              </div>
            ))}
            <div className='min-w-0 rounded-lg border px-3 py-2'>
              <div className='text-xs text-muted-foreground'>
                {t('accounts.totalTokens')}
              </div>
              <div className='mt-1 text-base font-semibold break-words tabular-nums'>
                <TokenCount value={account.usage.totalTokens} />
              </div>
            </div>
          </div>
        </section>
      </div>
      <section className='space-y-3'>
        <div className='flex flex-wrap items-center justify-between gap-2'>
          {/* ai-design-check-ignore-next-line use-shared-looks -- Existing shadcn-admin semantic heading; this project has no Heading component. */}
          <h3 className='text-sm font-semibold'>{t('accounts.modelUsage')}</h3>
          <span className='flex flex-wrap items-center gap-2 text-xs text-muted-foreground tabular-nums'>
            {t('upstreamAccounts.accountCharge')}{' '}
            <AccountCost
              value={
                usd?.estimatedAmount ??
                (account.usage.requestCount === 0 ? '0' : null)
              }
              coverage={account.usage}
            />
          </span>
        </div>
        <div className='hidden overflow-hidden rounded-lg border md:block'>
          <Table>
            <TableHeader>
              <TableRow>
                {[
                  'model',
                  'requests',
                  'success',
                  'input',
                  'output',
                  'cache',
                  'cost',
                  'lastRequest',
                ].map((key) => (
                  <TableHead key={key}>{t(`accounts.${key}`)}</TableHead>
                ))}
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((row) => (
                <TableRow key={row.model}>
                  <TableCell className='max-w-56 font-medium break-words whitespace-normal'>
                    {row.model}
                  </TableCell>
                  <TableCell>{f.number(row.requestCount)}</TableCell>
                  <TableCell>{f.percent(row.successRate)}</TableCell>
                  <TableCell>
                    <TokenCount value={row.inputTokens} />
                  </TableCell>
                  <TableCell>
                    <TokenCount value={row.outputTokens} />
                  </TableCell>
                  <TableCell>
                    <TokenCount value={row.cachedInputTokens} />
                  </TableCell>
                  <TableCell>
                    <AccountCost value={row.billingAmountUsd} coverage={row} />
                  </TableCell>
                  <TableCell className='whitespace-nowrap'>
                    {f.date(row.lastUsedAt)}
                  </TableCell>
                </TableRow>
              ))}
              {!rows.length && (
                <TableRow>
                  <TableCell
                    colSpan={8}
                    className='h-16 text-center text-muted-foreground'
                  >
                    {t('accounts.noTelemetry')}
                  </TableCell>
                </TableRow>
              )}
            </TableBody>
          </Table>
        </div>
        <div className='divide-y rounded-lg border md:hidden'>
          {rows.map((row) => (
            <div key={row.model} className='space-y-3 p-3'>
              <div className='flex min-w-0 justify-between gap-3 text-sm'>
                <strong className='min-w-0 break-all'>{row.model}</strong>
                <span className='shrink-0'>
                  <AccountCost value={row.billingAmountUsd} coverage={row} />
                </span>
              </div>
              <div className='grid grid-cols-3 gap-3 text-xs'>
                {(
                  [
                    ['requests', row.requestCount],
                    ['input', row.inputTokens],
                    ['output', row.outputTokens],
                    ['cache', row.cachedInputTokens],
                  ] as const
                ).map(([key, value]) => (
                  <div key={key}>
                    <div className='text-muted-foreground'>
                      {t(`accounts.${key}`)}
                    </div>
                    <div className='mt-1 break-words tabular-nums'>
                      {key === 'requests' ? (
                        f.number(value)
                      ) : (
                        <TokenCount value={value} />
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          ))}
          {!rows.length && (
            <div className='p-5 text-center text-sm text-muted-foreground'>
              {t('accounts.noTelemetry')}
            </div>
          )}
        </div>
      </section>
    </div>
  )
}
