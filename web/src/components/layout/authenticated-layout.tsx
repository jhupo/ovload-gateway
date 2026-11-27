import { Navigate, Outlet, useLocation } from '@tanstack/react-router'
import { motion } from 'motion/react'
import { getCookie } from '@/lib/cookies'
import { managementHomePath } from '@/lib/route-authority'
import { cn } from '@/lib/utils'
import { workspacePathEnabled } from '@/lib/workspace-visibility'
import { LayoutProvider } from '@/context/layout-provider'
import { SearchProvider } from '@/context/search-provider'
import { useWorkspaceVisibility } from '@/hooks/use-workspace-settings'
import { SidebarInset, SidebarProvider } from '@/components/ui/sidebar'
import { AppSidebar } from '@/components/layout/app-sidebar'
import { SkipToMain } from '@/components/skip-to-main'

type AuthenticatedLayoutProps = {
  children?: React.ReactNode
}

export function AuthenticatedLayout({ children }: AuthenticatedLayoutProps) {
  const defaultOpen = getCookie('sidebar_state') !== 'false'
  return (
    <SearchProvider>
      <LayoutProvider>
        <SidebarProvider defaultOpen={defaultOpen}>
          <SkipToMain />
          <AppSidebar />
          <SidebarInset
            className={cn(
              // Set content container, so we can use container queries
              '@container/content',

              // If layout is fixed, set the height
              // to 100svh to prevent overflow
              'has-data-[layout=fixed]:h-svh',

              // If layout is fixed and sidebar is inset,
              // set the height to 100svh - spacing (total margins) to prevent overflow
              'peer-data-[variant=inset]:has-data-[layout=fixed]:h-[calc(100svh-(var(--spacing)*4))]'
            )}
          >
            <div
              data-slot='workspace-route'
              className='flex min-h-0 flex-1 flex-col'
            >
              <WorkspaceGate>{children ?? <Outlet />}</WorkspaceGate>
            </div>
          </SidebarInset>
        </SidebarProvider>
      </LayoutProvider>
    </SearchProvider>
  )
}

function WorkspaceGate({ children }: { children: React.ReactNode }) {
  const path = useLocation({
    select: (location) => location.pathname.replace(/\/$/, ''),
  })
  const visibility = useWorkspaceVisibility()
  if (!workspacePathEnabled(path, visibility.data)) {
    if (!visibility.data) return null
    return (
      <Navigate
        to={
          path.startsWith('/user/') ? '/user/dashboard' : managementHomePath()
        }
        replace
      />
    )
  }
  return (
    <motion.div
      key={path}
      initial={{ opacity: 0.92, y: 4 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.14, ease: [0.22, 1, 0.36, 1] }}
      className='flex min-h-0 flex-1 flex-col'
    >
      {children}
    </motion.div>
  )
}
