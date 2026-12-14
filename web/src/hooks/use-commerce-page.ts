import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import type {
  OnChangeFn,
  PaginationState,
  SortingState,
} from '@tanstack/react-table'
import {
  commercePageKey,
  readCommercePage,
  type CommerceFilters,
} from '@/api/commerce'
import type {
  CommercePageCollections,
  CommerceScope,
} from '@/api/contracts/commerce'
import { useIdentitySession } from '@/stores/identity-session'
import type { ServerTableState } from '@/components/data-table/server-state'

const emptyPages: CommercePageCollections = {
  orders: { orders: [] },
  plans: { plans: [], records: [], users: [] },
  subscriptions: { plans: [], records: [], users: [] },
  subscribers: { records: [], users: [] },
  records: { records: [] },
  users: { users: [] },
  codes: { codes: [] },
  'code-history': { history: [] },
  redemptions: { redemptions: [] },
}

export function useCommercePage<S extends CommerceScope>(
  scope: S,
  filters: CommerceFilters = {},
  pageSize = 10
) {
  const session = useIdentitySession((s) => s.session)
  const key = JSON.stringify([session?.id, scope, filters])
  const [page, setPage] = useState({ key, pageIndex: 0, pageSize, total: 0 })
  const [sorting, setSorting] = useState<SortingState>(
    scope === 'plans' ? [{ id: 'sort', desc: false }] : []
  )
  if (page.key !== key)
    setPage({ key, pageIndex: 0, pageSize: page.pageSize, total: 0 })
  const pagination = {
    pageIndex: page.key === key ? page.pageIndex : 0,
    pageSize: page.pageSize,
  }
  const onPaginationChange: OnChangeFn<PaginationState> = (change) => {
    const next = typeof change === 'function' ? change(pagination) : change
    setPage({ key, ...next, total: page.total })
  }
  const onSortingChange: OnChangeFn<SortingState> = (change) => {
    setSorting(typeof change === 'function' ? change(sorting) : change)
    setPage({ ...page, key, pageIndex: 0 })
  }
  const params = new URLSearchParams({
    ...filters,
    page: String(pagination.pageIndex + 1),
    size: String(pagination.pageSize),
  })
  if (sorting[0]) {
    params.set('sort', sorting[0].id)
    params.set('desc', String(sorting[0].desc))
  }
  const audience = session?.audience ?? 'customer'
  const request = { audience, sessionId: session?.id, scope, params }
  const query = useQuery({
    queryKey: [
      ...commercePageKey(audience, session?.id, scope),
      params.toString(),
    ] as const,
    queryFn: ({ queryKey: [, audience, sessionId, , scope, search], signal }) =>
      readCommercePage({ audience, sessionId, scope, params: new URLSearchParams(search) }, signal),
    enabled: !!session,
    retry: false,
    refetchInterval:
      scope === 'subscriptions' || scope === 'records' ? 30000 : false,
  })
  const total = query.data?.total ?? (page.key === key ? page.total : 0)
  if (query.data && page.key === key) {
    const lastPage = Math.max(0, Math.ceil(total / pagination.pageSize) - 1)
    const pageIndex = Math.min(page.pageIndex, lastPage)
    if (total !== page.total || pageIndex !== page.pageIndex)
      setPage({ ...page, total, pageIndex })
  }
  return {
    ...(query.data ?? emptyPages[scope]),
    ready: !!query.data,
    error: query.error,
    fetching: query.isFetching,
    refresh: query.refetch,
    request,
    tableState: {
      pagination,
      sorting,
      onPaginationChange,
      onSortingChange,
      total,
    } satisfies ServerTableState,
  }
}
