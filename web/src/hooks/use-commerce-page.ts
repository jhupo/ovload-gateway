import { useEffect, useState } from 'react'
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
  const requestedPageIndex = page.key === key ? page.pageIndex : 0
  const params = new URLSearchParams({
    ...filters,
    page: String(requestedPageIndex + 1),
    size: String(page.pageSize),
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
  const lastPageIndex = Math.max(0, Math.ceil(total / page.pageSize) - 1)
  const pageIndex = query.data
    ? Math.min(requestedPageIndex, lastPageIndex)
    : requestedPageIndex
  const pagination = { pageIndex, pageSize: page.pageSize }
  useEffect(() => {
    if (page.key !== key || page.total !== total || page.pageIndex !== pageIndex) {
      setPage((current) =>
        current === page ? { ...page, key, total, pageIndex } : current
      )
    }
  }, [key, page, pageIndex, total])
  const onPaginationChange: OnChangeFn<PaginationState> = (change) => {
    const next = typeof change === 'function' ? change(pagination) : change
    setPage({ key, ...next, total })
  }
  const onSortingChange: OnChangeFn<SortingState> = (change) => {
    setSorting(change)
    setPage({ ...pagination, key, total, pageIndex: 0 })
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
