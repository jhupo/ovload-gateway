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

function isStaleChunkError(error: unknown) {
  const message =
    error instanceof Error ? error.message : typeof error === 'string' ? error : ''
  return /Failed to fetch dynamically imported module|Importing a module script failed|ChunkLoadError|Unable to preload CSS/i.test(
    message
  )
}

function RootErrorComponent({ error }: { error: unknown }) {
  useEffect(() => {
    if (!isStaleChunkError(error)) return
    const key = 'ovload:chunk-reload-at'
    const now = Date.now()
    try {
      const previous = Number(window.sessionStorage.getItem(key) ?? 0)
      if (Number.isFinite(previous) && now - previous < 30_000) return
      window.sessionStorage.setItem(key, String(now))
    } catch {
      // Ignore storage access errors and still attempt a fresh load.
    }
    window.location.reload()
  }, [error])

  if (error instanceof ApiError && error.status === 403) return <ForbiddenError />
  return <GeneralError />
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
  errorComponent: RootErrorComponent,
})
