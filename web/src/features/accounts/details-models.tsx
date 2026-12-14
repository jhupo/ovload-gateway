import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { upstreamAccounts } from '@/api/upstream-accounts'
import { DataTablePaginationControls } from '@/components/data-table/pagination'
import { Input } from '@/components/ui/input'
import { RequestErrorToast } from '@/components/request-error-toast'


export function Models({
  accountId,
  owner,
  enabled,
}: {
  accountId: string
  owner: string | undefined
  enabled: boolean
}) {
  const { t } = useTranslation()
  const [search, setSearch] = useState('')
  const [page, setPage] = useState(0)
  const [pageSize, setPageSize] = useState(50)
  const models = useQuery({
    queryKey: ['upstream-account-models', owner, accountId],
    queryFn: ({ signal }) => upstreamAccounts.models(accountId, signal),
    enabled,
    retry: false,
  })
  const filtered =
    models.data?.models.filter((model) =>
      `${model.id} ${model.label}`
        .toLocaleLowerCase('en-US')
        .includes(search.toLocaleLowerCase('en-US'))
    ) ?? []
  const pageCount = Math.max(1, Math.ceil(filtered.length / pageSize))
  const visiblePage = Math.min(page, pageCount - 1)
  return (
    <div className='space-y-3'>
      {/* ai-design-check-ignore-next-line no-style-overrides -- Model search aligns with the existing 32 px table toolbar. */}
      <Input
        className='h-8'
        value={search}
        maxLength={200}
        aria-label={t('upstreamAccounts.searchModels')}
        placeholder={t('upstreamAccounts.searchModels')}
        onChange={(event) => {
          setSearch(event.target.value)
          setPage(0)
        }}
      />
      {models.error ? (
        <RequestErrorToast message={models.error.message} retry={() => void models.refetch()} />
      ) : (
        <div className='max-h-96 divide-y overflow-y-auto rounded-lg border'>
          {filtered
            .slice(visiblePage * pageSize, (visiblePage + 1) * pageSize)
            .map((model) => (
              <div key={model.id} className='px-3 py-2 text-sm break-all'>
                <span>{model.id}</span>
                {model.label !== model.id && (
                  <div className='mt-1 text-xs text-muted-foreground'>
                    {model.label}
                  </div>
                )}
              </div>
            ))}
          {!filtered.length && (
            <div className='p-5 text-center text-sm text-muted-foreground'>
              {t(
                models.isPending
                  ? 'upstreamAccounts.loading'
                  : 'upstreamAccounts.empty'
              )}
            </div>
          )}
        </div>
      )}
      <DataTablePaginationControls
        pageIndex={visiblePage}
        pageSize={pageSize}
        pageCount={pageCount}
        onPageChange={setPage}
        onPageSizeChange={(size) => {
          setPageSize(size)
          setPage(0)
        }}
        disabled={models.isPending}
      />
    </div>
  )
}
