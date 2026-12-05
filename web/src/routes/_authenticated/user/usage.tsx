import { createFileRoute } from '@tanstack/react-router'
import { UserUsage } from '@/features/user-usage'

export const Route = createFileRoute('/_authenticated/user/usage')({
  validateSearch: (search: Record<string, unknown>): { request?: string } =>
    typeof search.request === 'string' && search.request.length <= 160 ? { request: search.request } : {},
  component: UserUsage,
})
