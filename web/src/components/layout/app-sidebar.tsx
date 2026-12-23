import { LayoutGroup } from 'motion/react'
import { useWorkspaceVisibility } from '@/hooks/use-workspace-settings'
import { Skeleton } from '@/components/ui/skeleton'
import { useLayout } from '@/context/layout-provider'
import {
  Sidebar,
  SidebarContent,
  SidebarHeader,
  SidebarRail,
} from '@/components/ui/sidebar'
import { AppTitle } from './app-title'
import { useSidebarData } from './data/sidebar-data'
import { NavGroup } from './nav-group'

export function AppSidebar({ pending = false }: { pending?: boolean }) {
  const { collapsible, variant } = useLayout()
  const visibility = useWorkspaceVisibility()
  return (
    <Sidebar collapsible={collapsible} variant={variant}>
      {pending || (visibility.isPending && !visibility.data) ? (
        <div aria-hidden='true' className='space-y-5 overflow-hidden p-3'>
          <Skeleton className='mb-9 h-8 w-3/4 group-data-[collapsible=icon]:w-full' />
          {Array.from({ length: 8 }, (_, index) => (
            <div key={index} className='flex items-center gap-3'>
              <Skeleton className='size-4 shrink-0' />
              <Skeleton className='h-4 w-1/2 group-data-[collapsible=icon]:hidden' />
            </div>
          ))}
        </div>
      ) : (
        <SidebarNavigation />
      )}
    </Sidebar>
  )
}

function SidebarNavigation() {
  const sidebarData = useSidebarData()
  return (
    <>
      <SidebarHeader>
        <AppTitle />
      </SidebarHeader>
      <SidebarContent>
        <LayoutGroup id='app-sidebar-nav'>
          {sidebarData.navGroups.map((props) => (
            <NavGroup key={props.title} {...props} />
          ))}
        </LayoutGroup>
      </SidebarContent>
      <SidebarRail />
    </>
  )
}
