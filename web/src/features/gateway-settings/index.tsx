import { useCallback, useEffect, useRef, useState } from 'react'
import { useBlocker } from '@tanstack/react-router'
import {
  Coins,
  RefreshCw,
  Save,
  RotateCcw,
  Settings2,
  Terminal,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  gatewaySettingsApi,
  type GatewaySettingsSnapshot,
  type GatewaySettingsUpdate,
} from '@/api/gateway-settings'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { Separator } from '@/components/ui/separator'
import { ConfigurationSection } from '@/components/configuration-section'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { MobileSettingsActions } from '@/components/settings-actions'
import { RequestErrorToast } from '@/components/request-error-toast'
import TabsVertical from '@/components/shadcn-space/tabs/tabs-06'
import { AccountProtectionSettings } from './account-protection-settings'
import {
  gatewayDraft,
  gatewayErrors,
  gatewayReplacement,
  numericFields,
  type GatewayDraft,
  type GatewayErrors,
  type GatewayFieldName,
  type NumericField,
} from './draft'
import { GatewayField } from './fields'
import { PricingSettings } from './pricing-settings'
import { RequestProfileSettings } from './request-profile-settings'
import {
  matchesGatewaySubmission,
  rebaseGatewayDraft,
  reconcileGatewayRevision,
} from './revision'
import { SchedulingSettings } from './scheduling-settings'

const gatewayTabs = [
  { id: 'basic', icon: Settings2 },
  { id: 'clientProfiles', icon: Terminal },
  { id: 'modelPricing', icon: Coins },
] as const

type GatewayTab = (typeof gatewayTabs)[number]['id']

function isGatewayTab(value: string): value is GatewayTab {
  return gatewayTabs.some(({ id }) => id === value)
}

const fieldGrid =
  'grid min-w-0 grid-cols-1 gap-4 @xl/gateway:grid-cols-2 @3xl/gateway:grid-cols-3'

export function GatewaySettings() {
  const sessionId = useIdentitySession((state) => state.session?.id)
  const canManage = useIdentitySession(
    (state) =>
      state.session?.audience === 'management' &&
      allows('security.settings.manage')
  )
  return (
    <GatewaySettingsPage
      key={`${sessionId}:${canManage}`}
      canManage={canManage}
    />
  )
}

type RevisionCheck =
  | { kind: 'unknown'; submission: GatewaySettingsUpdate }
  | { kind: 'rejected' }
  | { kind: 'pricing' }

type SaveReview =
  | { kind: 'ready' }
  | { kind: 'needs-check'; check: RevisionCheck }
  | { kind: 'conflict'; latest: GatewaySettingsSnapshot }

function GatewaySettingsPage({ canManage }: { canManage: boolean }) {
  const { t } = useTranslation()
  const tr = (key: string) => t('gatewaySettings.' + key)
  const real = (key: string) => t('realGatewaySettings.' + key)
  const [tab, setTab] = useState<GatewayTab>('basic')
  const [saved, setSaved] = useState<GatewayDraft | null>(null)
  const [draft, setDraft] = useState<GatewayDraft | null>(null)
  const [loading, setLoading] = useState(canManage)
  const [pending, setPending] = useState(false)
  const [loadFailed, setLoadFailed] = useState(false)
  const [review, setReview] = useState<SaveReview>({ kind: 'ready' })
  const [pricingDirty, setPricingDirty] = useState(false)
  const [pricingPending, setPricingPending] = useState(false)
  const [discard, setDiscard] = useState<
    GatewayTab | 'reload' | 'reset' | null
  >(null)
  const [errors, setErrors] = useState<GatewayErrors>({})
  const formRef = useRef<HTMLFormElement>(null)
  const loadController = useRef<AbortController | null>(null)
  const saveController = useRef<AbortController | null>(null)
  const gatewayDirty =
    !!draft && JSON.stringify(saved) !== JSON.stringify(draft)
  const busy = loading || pending || pricingPending
  const dirty = gatewayDirty || pricingDirty || review.kind !== 'ready'
  const blocker = useBlocker({
    shouldBlockFn: () => dirty || pending || pricingPending,
    enableBeforeUnload: dirty || pending || pricingPending,
    withResolver: true,
  })
  const applySnapshot = useCallback((snapshot: GatewaySettingsSnapshot) => {
    const next = gatewayDraft(snapshot)
    setSaved(next)
    setDraft(next)
    setReview({ kind: 'ready' })
    setErrors({})
  }, [])
  const reload = useCallback(async () => {
    loadController.current?.abort()
    const controller = new AbortController()
    loadController.current = controller
    setLoading(true)
    setLoadFailed(false)
    try {
      const snapshot = await gatewaySettingsApi.load(controller.signal)
      if (controller.signal.aborted) return
      applySnapshot(snapshot)
    } catch {
      if (!controller.signal.aborted) setLoadFailed(true)
    } finally {
      if (!controller.signal.aborted) setLoading(false)
    }
  }, [applySnapshot])
  useEffect(() => {
    if (canManage) {
      const controller = new AbortController()
      loadController.current = controller
      void gatewaySettingsApi
        .load(controller.signal)
        .then((snapshot) => {
          if (!controller.signal.aborted) applySnapshot(snapshot)
        })
        .catch(() => {
          if (!controller.signal.aborted) setLoadFailed(true)
        })
        .finally(() => {
          if (!controller.signal.aborted) setLoading(false)
        })
    }
    return () => {
      loadController.current?.abort()
      saveController.current?.abort()
    }
  }, [canManage, applySnapshot])

  function update<K extends keyof GatewayDraft>(
    key: K,
    value: GatewayDraft[K]
  ) {
    if (busy) return
    setDraft((current) => current && { ...current, [key]: value })
    setErrors((current) => ({ ...current, [key]: undefined }))
  }
  async function checkRevision(
    check: RevisionCheck,
    signal: AbortSignal,
    owner: string | undefined
  ) {
    try {
      const latest = await gatewaySettingsApi.load(signal)
      if (signal.aborted || useIdentitySession.getState().session?.id !== owner)
        return
      if (!saved || !draft) {
        applySnapshot(latest)
        setLoadFailed(false)
        return
      }
      if (
        check.kind === 'unknown' &&
        matchesGatewaySubmission(saved, check.submission, latest)
      ) {
        applySnapshot(latest)
        toast.success(real('saved'))
        return
      }
      if (latest.configRevision < saved.configRevision) {
        setReview({ kind: 'needs-check', check })
        setTab('basic')
        return
      }
      const refreshed =
        check.kind === 'pricing' ||
        (check.kind === 'unknown' && latest.configRevision === saved.configRevision)
          ? reconcileGatewayRevision(saved, draft, latest)
          : null
      if (refreshed) {
        setSaved(refreshed.saved)
        setDraft(refreshed.draft)
        setReview({ kind: 'ready' })
        if (check.kind === 'unknown')
          toast.info(real('saveNotApplied'))
      } else {
        setReview({ kind: 'conflict', latest })
        setTab('basic')
      }
    } catch {
      if (!signal.aborted && useIdentitySession.getState().session?.id === owner) {
        setReview({ kind: 'needs-check', check })
        setTab('basic')
      }
    }
  }
  async function verify(check: RevisionCheck) {
    if (saveController.current) return
    const controller = new AbortController()
    const owner = useIdentitySession.getState().session?.id
    saveController.current = controller
    setPending(true)
    setReview({ kind: 'needs-check', check })
    try {
      await checkRevision(check, controller.signal, owner)
    } finally {
      if (!controller.signal.aborted) setPending(false)
      if (saveController.current === controller) saveController.current = null
    }
  }
  async function save() {
    if (
      !draft ||
      !canManage ||
      busy ||
      saveController.current ||
      review.kind !== 'ready' ||
      loadFailed
    )
      return
    const issues = gatewayErrors(draft)
    setErrors(issues)
    const field = Object.keys(issues)[0] as GatewayFieldName | undefined
    if (field) {
      setTab('basic')
      const range =
        field in numericFields
          ? numericFields[field as NumericField]
          : undefined
      toast.error(
        range || issues[field] === 'modelError'
          ? t('realGatewaySettings.' + issues[field], {
              field: real(field),
              min: range?.min,
              max: range?.max,
            })
          : real('checkFields'),
        { id: 'gateway-settings-validation' }
      )
      requestAnimationFrame(() => {
        const form = formRef.current
        const selector =
          field === 'smartScheduling'
            ? '[aria-invalid="true"]'
            : `[name="${field}"][aria-invalid="true"]`
        form?.querySelector<HTMLElement>(selector)?.focus()
      })
      return
    }
    const controller = new AbortController()
    const owner = useIdentitySession.getState().session?.id
    saveController.current = controller
    setPending(true)
    try {
      const submission = gatewayReplacement(draft)
      const result = await gatewaySettingsApi.replace(submission, controller.signal)
      if (controller.signal.aborted || useIdentitySession.getState().session?.id !== owner)
        return
      switch (result.kind) {
        case 'committed':
          applySnapshot(result.snapshot)
          toast.success(real('saved'))
          break
        case 'rejected':
          if ([409, 412].includes(result.error.status)) {
            const check = { kind: 'rejected' } as const
            setReview({ kind: 'needs-check', check })
            await checkRevision(check, controller.signal, owner)
            break
          }
          toast.error(result.error.message, { id: 'gateway-settings-save' })
          break
        case 'unsent':
          toast.error(
            result.error instanceof Error ? result.error.message : real('saveNotApplied'),
            { id: 'gateway-settings-save' }
          )
          break
        case 'unknown': {
          const check = { kind: 'unknown', submission } as const
          setReview({ kind: 'needs-check', check })
          await checkRevision(check, controller.signal, owner)
          break
        }
      }
    } finally {
      if (!controller.signal.aborted) setPending(false)
      if (saveController.current === controller) saveController.current = null
    }
  }
  const controlsDisabled = !canManage || !draft || busy || review.kind !== 'ready'
  const numbers = (...keys: NumericField[]) => (
    <div className={fieldGrid}>
      {keys.map((name) => (
        <GatewayField
          key={name}
          name={name}
          value={draft?.[name] ?? ''}
          namespace='realGatewaySettings'
          min={numericFields[name].min}
          max={numericFields[name].max}
          type='number'
          disabled={controlsDisabled}
          error={errors[name]}
          onChange={(value) => update(name, value)}
        />
      ))}
    </div>
  )
  const actions = (
    <>
      <Button
        type='button'
        variant='outline'
        disabled={busy || !canManage}
        aria-label={real('reload')}
        title={real('reload')}
        onClick={() => {
          if (gatewayDirty || review.kind !== 'ready') setDiscard('reload')
          else void reload()
        }}
      >
        <RefreshCw className='size-4' />
        <span className='hidden md:inline'>{real('reload')}</span>
      </Button>
      <Button
        type='button'
        variant='outline'
        disabled={!gatewayDirty || busy || review.kind !== 'ready'}
        aria-label={tr('reset')}
        title={tr('reset')}
        onClick={() => setDiscard('reset')}
      >
        <RotateCcw className='size-4' />
        <span className='hidden md:inline'>{tr('reset')}</span>
      </Button>
      <Button
        type='submit'
        form='gateway-settings-form'
        aria-label={pending ? real('saving') : tr('save')}
        title={pending ? real('saving') : tr('save')}
        disabled={
          !gatewayDirty || controlsDisabled || loadFailed
        }
      >
        <Save className='size-4' />
        <span className='hidden md:inline'>
          {pending ? real('saving') : tr('save')}
        </span>
      </Button>
    </>
  )
  return (
    <>
      <Header fixed className='bg-background' />
      <Main id='content' fixed>
        <div
          data-slot='page-heading'
          className='flex min-w-0 shrink-0 flex-wrap items-center justify-between gap-3'
        >
          <div className='flex min-w-0 flex-wrap items-center gap-3'>
            <h1 className='text-2xl font-semibold'>{tr('title')}</h1>
          </div>
          {tab === 'basic' && (
            <div className='hidden shrink-0 gap-2 md:flex'>{actions}</div>
          )}
        </div>
        <TabsVertical
          fillContent={tab === 'modelPricing'}
          value={tab}
          onValueChange={(value) => {
            if (!isGatewayTab(value) || value === tab || busy || review.kind !== 'ready')
              return
            if (pricingDirty) setDiscard(value)
            else setTab(value)
          }}
          label={tr('title')}
          items={gatewayTabs.map(({ id, icon }) => ({ id, label: tr(id), icon }))}
        >
          <div
            className={cn(
              '@container/gateway min-w-0',
              tab === 'modelPricing'
                ? 'flex min-h-0 flex-1 flex-col gap-6'
                : 'space-y-6'
            )}
          >
            <h2 className='shrink-0 text-base font-semibold'>
              {tr(tab)}
            </h2>
            <Separator />
            {tab === 'modelPricing' ? (
              <PricingSettings
                onDirtyChange={setPricingDirty}
                onPendingChange={setPricingPending}
                onWritten={() => verify({ kind: 'pricing' })}
              />
            ) : tab === 'clientProfiles' ? (
              canManage ? (
                <RequestProfileSettings />
              ) : (
                <RequestErrorToast persistent message={real('forbidden')} />
              )
            ) : (
              <>
                {!canManage && <RequestErrorToast persistent message={real('forbidden')} />}
                {canManage && !draft && !loadFailed && (
                  <div role='status'>{real('loading')}</div>
                )}
                {loadFailed && (
                  <RequestErrorToast
                    message={real('loadFailed')}
                    retry={() => void reload()}
                  />
                )}
                {review.kind === 'needs-check' && (
                  <RequestErrorToast
                    message={real('saveFailed')}
                    retryLabel={real('checkSave')}
                    retry={() => verify(review.check)}
                    busy={busy}
                  />
                )}
                {review.kind === 'conflict' && (
                  <RequestErrorToast
                    message={t('realGatewaySettings.conflict', { revision: review.latest.configRevision })}
                    retryLabel={real('reviewChanges')}
                    busy={!saved || !draft || busy}
                    retry={() => {
                      if (!saved || !draft) return
                      const latest = review.latest
                      setSaved(gatewayDraft(latest))
                      setDraft(rebaseGatewayDraft(saved, draft, latest))
                      setErrors({})
                      setReview({ kind: 'ready' })
                    }}
                  />
                )}

                <form
                  id='gateway-settings-form'
                  ref={formRef}
                  noValidate
                  className='min-w-0 space-y-6'
                  onSubmit={(event) => {
                    event.preventDefault()
                    void save()
                  }}
                >
                  <SchedulingSettings
                    draft={draft}
                    errors={errors}
                    update={update}
                    disabled={controlsDisabled}
                  />
                  <AccountProtectionSettings
                    draft={draft}
                    errors={errors}
                    update={update}
                    disabled={controlsDisabled}
                  />
                  <ConfigurationSection title={real('refresh')}>
                    {numbers('refreshMarginSeconds', 'refreshConcurrency')}
                  </ConfigurationSection>
                  <ConfigurationSection title={real('retention')}>
                    {numbers(
                      'usageRetentionDays',
                      'opsEventRetentionDays',
                      'auditRetentionDays'
                    )}
                  </ConfigurationSection>
                </form>
              </>
            )}
          </div>
        </TabsVertical>
      </Main>
      {tab === 'basic' && (
        <MobileSettingsActions className='z-20 grid grid-cols-3 p-4 pb-[max(1rem,env(safe-area-inset-bottom,0px))] [&>button]:min-w-0'>
          {actions}
        </MobileSettingsActions>
      )}
      <ConfirmDialog
        open={discard !== null || blocker.status === 'blocked'}
        onOpenChange={(open) => {
          if (!open && !busy) {
            setDiscard(null)
            blocker.reset?.()
          }
        }}
        title={tr('discardTitle')}
        desc={<span className='sr-only'>{tr('discardTitle')}</span>}
        confirmText={tr('discard')}
        isLoading={busy}
        handleConfirm={() => {
          if (busy) return
          if (blocker.status === 'blocked') blocker.proceed()
          else if (discard === 'reload') void reload()
          else if (discard === 'reset') {
            setDraft(saved)
            setErrors({})
          } else if (discard) setTab(discard)
          setDiscard(null)
        }}
      />
    </>
  )
}
