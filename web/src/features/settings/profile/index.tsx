import { useTranslation } from 'react-i18next'
import { ContentSection } from '../components/content-section'
import { useUserWorkspace } from '@/hooks/use-user-workspace'
import { ProfileForm } from './profile-form'
import { ProfileInvitation } from './profile-invitation'

export function SettingsProfile() {
  const { t } = useTranslation()
  const customer = useUserWorkspace()
  return (
    <ContentSection title={t('personalProfile.title')}>
      <ProfileForm />
      {customer && <ProfileInvitation />}
    </ContentSection>
  )
}
