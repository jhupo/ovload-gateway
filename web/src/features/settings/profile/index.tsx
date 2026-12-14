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
        <div
          id='mail-preference'
          className='mt-5 flex max-w-3xl items-center justify-between gap-4 rounded-xl border bg-card p-5'
        >
          <div>
            <label className='font-medium' htmlFor='mail-subscription'>
              {t('campaign.preference')}
            </label>
            <p className='mt-1 text-sm text-muted-foreground'>
              {t('campaign.preferenceHelp')}
            </p>
          </div>
          <SwitchLabeled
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
      )}
    </ContentSection>
  )
}
