import { Gift, UserRound } from 'lucide-react'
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
      id: 'redeem',
      label: t('userWorkspace.redeem'),
      url: '/user/redeem',
      icon: Gift,
    },
  ]
}
