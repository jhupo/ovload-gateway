import { type LinkProps } from '@tanstack/react-router'

type BaseNavItem = {
  title: string
  badge?: string
  icon?: React.ElementType
  disabled?: boolean
}

type NavDestination = BaseNavItem & {
  url: LinkProps['to'] | (string & {})
}

type NavLink = NavDestination & {
  pages?: readonly NavDestination[]
  items?: never
}

type NavCollapsible = BaseNavItem & {
  defaultOpen?: boolean
  items: NavDestination[]
  url?: never
}

type NavItem = NavCollapsible | NavLink

type NavGroup = {
  title: string
  items: NavItem[]
}

type SidebarData = {
  navGroups: NavGroup[]
}

export type { SidebarData, NavGroup, NavItem, NavCollapsible, NavLink }
