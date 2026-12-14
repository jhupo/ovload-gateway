import { createFileRoute } from '@tanstack/react-router'
import { loadLegalPage } from '@/features/legal/query'

export const Route = createFileRoute('/legal/')({
  loaderDeps: ({ search }) => ({ lang: search.lang }),
  loader: ({ deps, context }) => loadLegalPage(context.queryClient, deps),
})
