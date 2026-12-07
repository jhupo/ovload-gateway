import { Gift, ReceiptText, Tickets, UserRound } from 'lucide-react'
import { useTranslation } from 'react-i18next'

export function useUserSettingsItems() {
  const { t } = useTranslation()
  return [
    {
      id: 'profile',
      label: t('personalProfile.title'),
      url: '/user/settings',
      icon: UserRound,
    },
    {
      id: 'subscriptions',
      label: t('userWorkspace.subscriptions'),
      url: '/user/subscriptions',
      icon: Tickets,
    },
    {
      id: 'orders',
      label: t('userWorkspace.orders'),
      url: '/user/orders',
      icon: ReceiptText,
    },
    {
      id: 'redeem',
      label: t('userWorkspace.redeem'),
      url: '/user/redeem',
      icon: Gift,
    },
  ]
}
