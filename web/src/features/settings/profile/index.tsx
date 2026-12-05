import { useTranslation } from 'react-i18next'
import { ContentSection } from '../components/content-section'
import { useUserWorkspace } from '@/hooks/use-user-workspace'
import { CustomerSessions } from './customer-sessions'
import { ProfileForm } from './profile-form'

export function SettingsProfile() {
  const { t } = useTranslation()
  const customer = useUserWorkspace()
  return (
    <ContentSection title={t('personalProfile.title')}>
      <ProfileForm />
      {customer && <CustomerSessions />}
    </ContentSection>
  )
}
