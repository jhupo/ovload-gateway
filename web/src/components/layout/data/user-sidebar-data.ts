import {
  ArrowRightLeft,
  BadgeDollarSign,
  BookOpen,
  ChartNoAxesCombined,
  CreditCard,
  Gift,
  Handshake,
  HeartPulse,
  KeyRound,
  LayoutDashboard,
  Settings,
  UserPlus,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { workspacePathEnabled } from '@/lib/workspace-visibility'
import { useWorkspaceVisibility } from '@/hooks/use-workspace-settings'
import { useUserSettingsItems } from '@/features/settings/navigation'
import type { NavItem, SidebarData } from '../types'

export function useUserSidebarData(): SidebarData {
  const { t } = useTranslation()
  const settingsItems = useUserSettingsItems()
  const visibility = useWorkspaceVisibility()
  return {
    navGroups: [
      {
        title: t('sidebar.general'),
        items: [
          {
            title: t('sidebar.dashboard'),
            url: '/user/dashboard',
            icon: LayoutDashboard,
          },
          {
            title: t('userWorkspace.apiKeys'),
            url: '/user/api-keys',
            icon: KeyRound,
          },
          {
            title: t('userWorkspace.usage'),
            url: '/user/usage',
            icon: ChartNoAxesCombined,
          },
          {
            title: t('userWorkspace.recharge'),
            url: '/user/recharge',
            icon: CreditCard,
          },
        ],
      },
      {
        title: t('sidebar.pages'),
        items: [
          {
            title: t('sidebar.channel_status'),
            url: '/user/channel-status',
            icon: HeartPulse,
          },
          { title: t('lottery.title'), url: '/user/lottery', icon: Gift },
        ],
      },
      {
        title: t('sidebar.features'),
        items: [
          {
            title: t('sidebar.referrals'),
            icon: Handshake,
            defaultOpen: true,
            items: [
              {
                title: t('personalReferrals.invitations'),
                url: '/user/referrals/invitations',
                icon: UserPlus,
              },
              {
                title: t('personalReferrals.rebates'),
                url: '/user/referrals/rebates',
                icon: BadgeDollarSign,
              },
              {
                title: t('personalReferrals.transfers'),
                url: '/user/referrals/transfers',
                icon: ArrowRightLeft,
              },
            ],
          },
        ],
      },
      {
        title: t('sidebar.other'),
        items: [
          {
            title: t('sidebar.settings'),
            icon: Settings,
            defaultOpen: true,
            items: settingsItems.map(({ label, ...item }) => ({
              ...item,
              title: label,
            })),
          },
          { title: t('helpCenter.title'), url: '/user/developer', icon: BookOpen },
        ],
      },
    ]
      .map((group) => ({
        ...group,
        items: group.items.flatMap<NavItem>((item) => {
          if (item.items) {
            const items = item.items.filter(
              (child) =>
                !child.url || workspacePathEnabled(child.url, visibility.data)
            )
            return items.length ? [{ ...item, items }] : []
          }
          return !item.url || workspacePathEnabled(item.url, visibility.data)
            ? [item]
            : []
        }),
      }))
      .filter((group) => group.items.length > 0),
  }
}
