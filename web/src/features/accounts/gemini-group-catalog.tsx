import { RequestErrorToast } from '@/components/request-error-toast'
import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { upstreamAccounts, type GroupCatalogDiagnostics, type UpstreamAccount } from '@/api/upstream-accounts'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'

export function GeminiGroupCatalog({ account, owner }: { account: UpstreamAccount; owner: string }) {
  const { t } = useTranslation()
  const [selected, setSelected] = useState('')
  const group = account.groups.find((item) => item.id === selected) ?? account.groups[0]
  const query = useQuery({
    queryKey: ['account-group-catalog', owner, account.id, group?.id],
    queryFn: ({ signal }) => upstreamAccounts.groupCatalog(account.id, group!.id, signal),
    enabled: !!group,
    retry: false,
  })
  return (
    <section className='space-y-3 rounded-lg border p-3' aria-label={t('upstreamAccounts.groupCatalog')}>
      <div className='flex flex-wrap items-center justify-between gap-2'>
        <h3 className='text-sm font-semibold'>{t('upstreamAccounts.groupCatalog')}</h3>
        {group && (
          <Select value={group.id} onValueChange={setSelected}>
            <SelectTrigger
              aria-label={t('upstreamAccounts.groups')}
              className='max-w-full'
            >
              <SelectValue placeholder={t('upstreamAccounts.groups')} />
            </SelectTrigger>
            <SelectContent>
              {account.groups.map((item) => (
                <SelectItem key={item.id} value={item.id}>
                  {item.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
      </div>
      {!group ? <p className='text-sm'>{t('upstreamAccounts.groupCatalogUnbound')}</p>
        : query.isError ? (
          <RequestErrorToast message={query.error.message} retry={query.refetch} busy={query.isFetching} />
        ) : query.data ? <GroupCatalogResult result={query.data} />
        : <p role='status' className='text-sm'>{t('upstreamAccounts.loading')}</p>}
    </section>
  )
}

function GroupCatalogResult({ result }: { result: GroupCatalogDiagnostics }) {
  const { t } = useTranslation()
  const state = !result.groupEnabled ? 'groupCatalogDisabled'
    : !result.accountInScope ? 'groupCatalogOutside'
    : !result.rows.length ? 'groupCatalogEmpty' : null
  if (state) return <p className='text-sm'>{t(`upstreamAccounts.${state}`)}</p>
  return (
    <>
      <p className='text-xs text-muted-foreground'>
        {t('upstreamAccounts.groupCatalogRevision', { revision: result.configRevision })}
      </p>
      <Table>
        <TableHeader><TableRow>
          {['groupCatalogExact', 'groupCatalogPublic', 'groupCatalogAccess', 'groupCatalogPrice', 'groupCatalogOutcome'].map((key) => (
            <TableHead key={key}>{t(`upstreamAccounts.${key}`)}</TableHead>
          ))}
        </TableRow></TableHeader>
        <TableBody>
          {result.rows.map((row) => (
            <TableRow key={JSON.stringify([row.modelId, row.publicModelId])}>
              <TableCell className='font-mono text-xs break-all whitespace-normal'>{row.modelId}</TableCell>
              <TableCell className='font-mono text-xs break-all whitespace-normal'>{row.publicModelId}</TableCell>
              <TableCell>{t(row.groupAuthorized ? 'upstreamAccounts.groupAllowed' : 'upstreamAccounts.groupExcluded')}</TableCell>
              <TableCell>{row.priced ? t('upstreamAccounts.groupPriceAvailable')
                : row.reason === 'missing_price' ? t('upstreamAccounts.groupPriceMissing') : '—'}</TableCell>
              <TableCell className='whitespace-normal'>
                {t(`upstreamAccounts.groupOutcome.${row.published ? 'published' : row.reason}`, { defaultValue: row.reason })}
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </>
  )
}
