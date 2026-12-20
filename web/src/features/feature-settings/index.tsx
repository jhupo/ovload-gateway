import { useRef, useState } from 'react'
import { Gift, Save, ShieldCheck } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { type FeatureSettingsValues } from '@/api/workspace-settings'
import { useIdentitySession } from '@/stores/identity-session'
import { useFeatureSettings } from '@/hooks/use-workspace-settings'
import { Button } from '@/components/ui/button'
import { Separator } from '@/components/ui/separator'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import TabsVertical from '@/components/shadcn-space/tabs/tabs-06'
import { QueryState } from '@/components/query-state'
import { MobileSettingsActions } from '@/components/settings-actions'
import { SettingsDiscardDialog } from '@/components/settings-discard-dialog'
import { auditErrors, defaultAuditDraft, normalizeAuditDraft } from './audit-draft'
import { AuditSettings } from './audit-settings'
import {
  defaultReferralDraft,
  normalizeReferral,
  referralErrors,
} from './referral-draft'
import { ReferralSettings } from './referral-settings'

export function FeatureSettings() {
  const owner = useIdentitySession((state) => state.session?.id)
  return <FeatureSettingsContent key={owner ?? 'signed-out'} />
}

function FeatureSettingsContent() {
  const { t } = useTranslation()
  const [tab, setTab] = useState('security')
  const [resetOpen, setResetOpen] = useState(false)
  const referralRef = useRef<HTMLFormElement>(null)
  const auditRef = useRef<HTMLFormElement>(null)
  const settings = useFeatureSettings({
    audit: defaultAuditDraft,
    referral: defaultReferralDraft,
  })
  const { audit, referral } = settings.draft
  const [secretDraft, setSecretDraft] = useState<Record<string, string | null>>(
    {}
  )
  const setAudit = (audit: FeatureSettingsValues['audit']) => {
    const ids = new Set(audit.shared.endpoints.map((node) => node.id))
    setSecretDraft((current) => Object.fromEntries(Object.entries(current).filter(([id]) => ids.has(id))))
    settings.setDraft({ ...settings.draft, audit })
  }
  const setReferral = (referral: FeatureSettingsValues['referral']) =>
    settings.setDraft({ ...settings.draft, referral })
  const [auditValidation, setAuditValidation] = useState<
    Record<string, string>
  >({})
  const [referralValidation, setReferralValidation] = useState<
    Record<string, string>
  >({})
  const dirty =
    settings.dirty || Object.values(secretDraft).some((v) => v !== '')
  const saving = settings.saving
  async function saveDraft() {
    const normalizedAudit = normalizeAuditDraft(audit)
    const auditIssues = auditErrors(normalizedAudit)
    const referralIssues = referralErrors(referral)
    setAuditValidation(auditIssues)
    setReferralValidation(referralIssues)
    const isAudit = Object.keys(auditIssues).length > 0
    const issues = isAudit ? auditIssues : referralIssues
    if (Object.keys(issues).length) {
      setTab(isAudit ? 'security' : 'referral')
      toast.error(
        t(
          `${isAudit ? 'auditSettings' : 'referralSettings'}.${Object.values(issues)[0]}`
        )
      )
      requestAnimationFrame(() =>
        (isAudit ? auditRef : referralRef).current
          ?.querySelector<HTMLElement>('[aria-invalid="true"]')
          ?.focus()
      )
      return
    }
    try {
      await settings.save(
        { audit: normalizedAudit, referral: normalizeReferral(referral) },
        Object.fromEntries(Object.entries(secretDraft).filter(([, value]) => value !== ''))
      )
      setSecretDraft({})
    } catch {
      // The mutation exposes the failure and retry action through QueryState.
    }
  }
  const actions = (
    <>
      <Button variant='outline' disabled={!dirty || saving} onClick={() => setResetOpen(true)}>
        {t('generalSettings.reset')}
      </Button>
      <Button disabled={!dirty || settings.blocked} onClick={() => void saveDraft()}>
        <Save aria-hidden='true' className='size-4' />
        {t(saving ? 'generalSettings.saving' : 'generalSettings.save')}
      </Button>
    </>
  )
  return (
    <>
      <Header fixed className='bg-background' />
      <Main id='content' fixed className='pb-24 md:pb-6'>
        <div
          data-slot='page-heading'
          className='flex flex-wrap items-center gap-3'
        >
          <h1 className='text-2xl font-semibold tracking-tight'>
            {t('featureSettings.title')}
          </h1>
          <div className='ms-auto hidden gap-2 md:flex'>{actions}</div>
        </div>
        {settings.saveError ? <QueryState error={settings.saveError} retry={saveDraft} busy={saving} /> : null}
        {!settings.ready ? <QueryState variant='form' error={settings.error} retry={settings.refetch} busy={settings.fetching} /> : <TabsVertical
          value={tab}
          onValueChange={setTab}
          label={t('featureSettings.title')}
          items={[
            {
              id: 'security',
              label: t('featureSettings.security'),
              icon: ShieldCheck,
            },
            {
              id: 'referral',
              label: t('featureSettings.referral'),
              icon: Gift,
            },
          ]}
        >
          <div className='@container/features min-w-0 space-y-6'>
            <h2 className='shrink-0 text-base font-semibold'>
              {t('featureSettings.' + tab)}
            </h2>
            <Separator />

            <fieldset
              disabled={settings.blocked}
              aria-busy={settings.busy}
              className='min-w-0 space-y-6'
            >
              {tab === 'security' && (
                <AuditSettings
                  credentials={{
                    draft: secretDraft,
                    set: (id, value) =>
                      setSecretDraft((current) => ({
                        ...current,
                        [id]: value,
                      })),
                    has: settings.hasAuditSecrets,
                    dirty,
                  }}
                  value={audit}
                  errors={auditValidation}
                  formRef={auditRef}
                  onSave={saveDraft}
                  onChange={(value) => {
                    setAudit(value)
                    setAuditValidation({})
                  }}
                />
              )}
              {tab === 'referral' && (
                <ReferralSettings
                  value={referral}
                  errors={referralValidation}
                  formRef={referralRef}
                  onSave={saveDraft}
                  onChange={(value) => {
                    setReferral(value)
                    setReferralValidation({})
                  }}
                />
              )}
            </fieldset>
          </div>
        </TabsVertical>}
      </Main>
      <MobileSettingsActions>{actions}</MobileSettingsActions>
      <SettingsDiscardDialog
        title={t('generalSettings.discard')}
        cancelText={t('generalSettings.cancel')}
        confirmText={t('generalSettings.discardAction')}
        dirty={dirty || saving}
        resetOpen={resetOpen}
        onResetOpenChange={setResetOpen}
        onDiscard={() => {
          settings.reset()
          setSecretDraft({})
          setReferralValidation({})
          setAuditValidation({})
        }}
      />
    </>
  )
}
