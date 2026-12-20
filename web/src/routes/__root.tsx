import { useEffect } from 'react'
import { type QueryClient } from '@tanstack/react-query'
import { createRootRouteWithContext, Outlet } from '@tanstack/react-router'
import { ReactQueryDevtools } from '@tanstack/react-query-devtools'
import { TanStackRouterDevtools } from '@tanstack/react-router-devtools'
import { Toaster } from '@/components/ui/sonner'
import { NavigationProgress } from '@/components/navigation-progress'
import { DatabaseRestoreProgress } from '@/features/data-backup/restore-progress'
import { pendingDatabaseRestore } from '@/lib/database-restore'
import { GeneralError } from '@/features/errors/general-error'
import { NotFoundError } from '@/features/errors/not-found-error'
import { ForbiddenError } from '@/features/errors/forbidden'
import { ApiError } from '@/api/errors'
import { useSiteIdentity } from '@/hooks/use-site-identity'

function SiteIdentityMeta() {
  const { data: identity } = useSiteIdentity()
  const title = identity?.name.trim() || 'Ovload Gateway'
  const favicon = identity?.logo_url?.trim() || '/images/favicon.svg'

  useEffect(() => {
    document.title = title
  }, [title])

  useEffect(() => {
    const icon = document.createElement('link')
    icon.rel = 'icon'
    icon.href = favicon
    document.head
      .querySelectorAll('link[rel="icon"]')
      .forEach((link) => link.remove())
    document.head.append(icon)
  }, [favicon])

  return null
}

export const Route = createRootRouteWithContext<{
  queryClient: QueryClient
}>()({
  component: () => {
    const restore = pendingDatabaseRestore()
    return (
      <>
        <SiteIdentityMeta />
        {restore ? <DatabaseRestoreProgress job={restore} /> : (
          <>
            <NavigationProgress />
            <Outlet />
          </>
        )}
        <Toaster duration={5000} richColors />
        {!restore && import.meta.env.VITE_DEVTOOLS === 'true' && (
          <>
            <ReactQueryDevtools buttonPosition='bottom-left' />
            <TanStackRouterDevtools position='bottom-right' />
          </>
        )}
      </>
    )
  },
  notFoundComponent: NotFoundError,
  errorComponent: (props) => props.error instanceof ApiError && props.error.status === 403
    ? <ForbiddenError /> : <GeneralError />,
})
