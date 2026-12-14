import { createFileRoute } from '@tanstack/react-router'
import { loadLegalPage } from '@/features/legal/query'

export const Route = createFileRoute('/legal/$slug_/versions/$releaseId')({
  loaderDeps: ({ search }) => ({ lang: search.lang }),
  loader: ({ params, deps, context }) => loadLegalPage(context.queryClient, { ...params, ...deps }),
})
