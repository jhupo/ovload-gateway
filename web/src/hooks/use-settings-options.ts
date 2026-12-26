import { useQuery } from '@tanstack/react-query'
import { listAccountGroups, type AccountGroup } from '@/api/account-groups'
import { customersApi } from '@/api/customers'
import { allows, useIdentitySession } from '@/stores/identity-session'
import type { User } from '@/api/contracts/users'
import { useErrorToast } from './use-error-toast'

const emptyGroups: AccountGroup[] = []
const emptyUsers: User[] = []

export function groupOptionsQueryKey(owner: string | undefined) {
  return ['settings-group-options', owner] as const
}

export function useSettingsGroupsQuery(enabled = true) {
  const owner = useIdentitySession((state) => state.session?.id)
  useIdentitySession((state) => state.grants)
  const permitted = !!owner && allows('provider_accounts.read')
  const query = useQuery({
    queryKey: groupOptionsQueryKey(permitted ? owner : undefined),
    enabled: enabled && permitted,
    queryFn: async ({ signal }) => {
      const items: AccountGroup[] = []
      let page = 1
      let totalPages: number
      do {
        const result = await listAccountGroups(
          { page, pageSize: 200, sort: 'name' },
          signal
        )
        items.push(...result.items)
        totalPages = result.page.totalPages
        page++
      } while (page <= totalPages)
      return items
    },
  })
  useErrorToast(enabled ? query.error?.message : undefined, 'settings-group-options', {
    retry: query.refetch,
    busy: query.isFetching,
  })
  return query
}

export function useSettingsGroups(enabled = true) {
  return useSettingsGroupsQuery(enabled).data ?? emptyGroups
}

export function useSettingsUsers(search?: string) {
  const owner = useIdentitySession((state) => state.session?.id)
  useIdentitySession((state) => state.grants)
  const query = useQuery({
    queryKey: ['settings-customer-options', owner, search],
    enabled: !!owner && allows('identity.users.read'),
    queryFn: async ({ signal }) => {
      const result = await customersApi.list(
        { page: 1, page_size: 50, query: search },
        signal
      )
      return result.items.map(
        (record): User => ({
          id: record.id,
          displayId: record.displayId,
          tenantId: record.tenant_id,
          record,
          username: record.display_name,
          email: record.email,
          role: 'user',
          status: record.status,
          concurrencyLimit: record.max_concurrency,
          rpmLimit: record.requests_per_minute,
          notes: record.notes,
          balanceUsd: record.balance_usd,
          createdAt: new Date(record.created_at),
          lastActiveAt: record.last_active_at
            ? new Date(record.last_active_at)
            : null,
          lastCalledAt: record.last_called_at
            ? new Date(record.last_called_at)
            : null,
        })
      )
    },
  })
  useErrorToast(query.error?.message, 'settings-customer-options')
  return query.data ?? emptyUsers
}
