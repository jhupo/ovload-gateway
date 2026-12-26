import { Navigate, Outlet, useMatches } from '@tanstack/react-router'
import { useIdentitySession } from '@/stores/identity-session'
import { getCookie } from '@/lib/cookies'
import { managementHomePath } from '@/lib/route-authority'
import { cn } from '@/lib/utils'
import { workspacePathEnabled } from '@/lib/workspace-visibility'
import { LayoutProvider } from '@/context/layout-provider'
import { SearchProvider } from '@/context/search-provider'
import { CommandMenu } from '@/components/command-menu'
import { useWorkspaceVisibility } from '@/hooks/use-workspace-settings'
import { Skeleton } from '@/components/ui/skeleton'
import { SidebarInset, SidebarProvider } from '@/components/ui/sidebar'
import { AppSidebar } from '@/components/layout/app-sidebar'
import { SkipToMain } from '@/components/skip-to-main'
import { QueryState } from '@/components/query-state'
import { Main } from './main'
import { Header } from './header'

type AuthenticatedLayoutProps = {
  pending?: boolean
  children?: React.ReactNode
}

export function AuthenticatedLayout({ children, pending = false }: AuthenticatedLayoutProps) {
  const signedIn = useIdentitySession((state) => !!state.session)
  if (!pending && !signedIn) return <Navigate to='/sign-in' replace />
  const defaultOpen = getCookie('sidebar_state') !== 'false'
  return (
    <SearchProvider>
      {!pending && <CommandMenu />}
      <LayoutProvider>
        <SidebarProvider defaultOpen={defaultOpen}>
          {!pending && <SkipToMain />}
          <AppSidebar pending={pending} />
          <SidebarInset
            className={cn(
              // Set content container, so we can use container queries
              '@container/content',

              // If layout is fixed, set the height to 100svh on desktop viewports;
              // on mobile (< lg) allow full-page scrolling so stacked cards/tables are never clipped.
              'lg:has-data-[layout=fixed]:h-svh',

              // If layout is fixed and sidebar is inset,
              // set the height to 100svh - spacing (total margins) on desktop viewports.
              'lg:peer-data-[variant=inset]:has-data-[layout=fixed]:h-[calc(100svh-(var(--spacing)*4))]'
            )}
          >
            {pending ? <HeaderSkeleton /> : <Header fixed />}
            <div
              data-slot='workspace-route'
              className='flex min-h-0 flex-1 flex-col'
            >
              {pending ? (
                <WorkspacePending />
              ) : (
                <WorkspaceGate>{children ?? <Outlet />}</WorkspaceGate>
              )}
            </div>
          </SidebarInset>
        </SidebarProvider>
      </LayoutProvider>
    </SearchProvider>
  )
}

export function PendingWorkspaceLayout() {
  return <AuthenticatedLayout pending />
}

function WorkspacePending() {
  return (
    <>
      <Main fixed>
        <div data-slot='page-heading' className='flex h-15 items-center justify-between'>
          <Skeleton className='h-7 w-1/3 max-w-44' />
          <Skeleton className='h-9 w-20' />
        </div>
        <div className='flex items-center gap-3'>
          <Skeleton className='h-9 w-1/2 max-w-64' />
          <Skeleton className='h-9 w-20' />
        </div>
        <div className='min-h-0 overflow-hidden rounded-md border bg-card'>
          <QueryState />
        </div>
      </Main>
    </>
  )
}

function HeaderSkeleton() {
  return (
    <div aria-hidden='true' className='border-b pt-[env(safe-area-inset-top,0px)]'>
      <div className='flex h-16 items-center justify-end gap-3 px-4 sm:px-6'>
        <Skeleton className='me-auto size-7 lg:hidden' />
        <Skeleton className='size-6 rounded-full' />
        <Skeleton className='size-6 rounded-full' />
        <Skeleton className='size-9 rounded-full' />
      </div>
    </div>
  )
}

function WorkspaceGate({ children }: { children: React.ReactNode }) {
  // During redirects the URL can change before the old outlet unmounts. Gate the rendered match.
  const path = useMatches({
    select: (matches) => matches.at(-1)?.pathname.replace(/\/$/, '') ?? '',
  })
  const visibility = useWorkspaceVisibility()
  const requiresVisibility = !workspacePathEnabled(path, undefined)
  if (requiresVisibility && (visibility.isError || !visibility.data)) {
    if (!visibility.isError) return <WorkspacePending />
    return (
      <Main>
        <QueryState error={visibility.error} busy={visibility.isFetching} retry={visibility.refetch} />
      </Main>
    )
  }
  if (!workspacePathEnabled(path, visibility.data)) {
    if (visibility.isFetching) return <WorkspacePending />
    return (
      <Navigate
        to={
          path.startsWith('/user/') ? '/user/dashboard' : managementHomePath()
        }
        replace
      />
    )
  }
  return <div className='flex min-h-0 flex-1 flex-col'>{children}</div>
}
