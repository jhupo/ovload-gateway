import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { useIdentitySession } from '@/stores/identity-session'
import { useEngagement } from '@/hooks/use-engagement'
import { ContentSection } from '@/components/layout/content-section'
import { SwitchLabeled } from '@/components/shadcn-space/switch/switch-07'
import { ProfileForm } from './profile-form'

export function SettingsProfile() {
  const { t } = useTranslation()
  const customer = useIdentitySession((s) => s.session?.audience === 'customer')
  const preference = useEngagement<{ enabled: boolean }>(
    'mail-preference',
    customer
  )
  return (
    <ContentSection title={t('personalProfile.title')}>
      <ProfileForm />
      {customer && (
        <div className='pb-[calc(6rem+env(safe-area-inset-bottom))] md:pb-6'>
          <div
            id='mail-preference'
            className='mt-5 flex max-w-5xl items-center justify-between gap-4 rounded-xl border bg-card px-5 py-3.5'
          >
            <label className='font-medium' htmlFor='mail-subscription'>
              {t('campaign.preference')}
            </label>
            <SwitchLabeled
              containedMotion
              id='mail-subscription'
              disabled={!preference.data || preference.busy}
              checked={preference.data?.enabled ?? false}
              onCheckedChange={(enabled) =>
                void preference
                  .execute({ op: 'mail_preference', enabled })
                  .then(() => toast.success(t('identity.saved')))
                  .catch(() => {})
              }
            />
          </div>
        </div>
      )}
    </ContentSection>
  )
}
