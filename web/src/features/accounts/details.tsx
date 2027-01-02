import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Brain, Loader2, RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { ApiError } from '@/api/errors'
import { upstreamAccounts, type AccountResetCredit, type ConsumeResetCredit, type UpstreamAccount } from '@/api/upstream-accounts'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { QueryState } from '@/components/query-state'
import { RequestErrorToast } from '@/components/request-error-toast'
import { GeminiGroupCatalog } from './gemini-group-catalog'
import { type AccountPanel } from './panels'
import { AccountIdentity, AccountProvider, AccountPlan, AccountStatus } from './presentation'
import { invalidateAccountQueries } from './query-cache'
import { useAccountFormat } from './details-format'
import { Usage } from './details-usage'
import { ResetCredits } from './details-credits'
import { Profile } from './details-profile'
import { Models } from './details-models'

type ResetIntent = {
  command: ConsumeResetCredit
  inFlight: boolean
  uncertain: boolean
}

// Preserve the provider idempotency command when its dialog is dismissed.
const resetIntents = new Map<string, ResetIntent>()
const resetListeners = new Set<() => void>()
let resetVersion = 0
function publishResetIntents() {
  resetVersion += 1
  resetListeners.forEach((listener) => listener())
}
function subscribeResetIntents(listener: () => void) {
  resetListeners.add(listener)
  return () => {
    resetListeners.delete(listener)
  }
}
const resetSnapshot = () => resetVersion
useIdentitySession.subscribe((state, previous) => {
  if (state.session?.id !== previous.session?.id) {
    resetIntents.clear()
    publishResetIntents()
  }
})
const resetIntentKey = (owner: string | undefined, accountId: string) =>
  `${owner ?? ''}:${accountId}`

export function AccountDetails({
  onProbe,
  probingDisabled,
  account,
  panel,
  onClose,
  restoreFocus,
}: {
  account: UpstreamAccount
  onProbe: (account: UpstreamAccount) => void
  probingDisabled: boolean
  panel: AccountPanel
  onClose: () => void
  restoreFocus: () => void
}) {
  const { t } = useTranslation()
  const f = useAccountFormat()
  const owner = useIdentitySession((state) => state.session?.id)
  useIdentitySession((state) => state.grants)
  const client = useQueryClient()
  const canRead = !!owner && allows('provider_accounts.read')
  const canManage = allows('provider_accounts.manage')
  const [refreshing, setRefreshing] = useState(false)
  useSyncExternalStore(subscribeResetIntents, resetSnapshot)
  const [selectedReset, setSelectedReset] = useState<AccountResetCredit | null>(
    null
  )
  const [resetResult, setResetResult] = useState<string | null>(null)
  const heading = useRef<HTMLHeadingElement>(null)
  const body = useRef<HTMLDivElement>(null)
  const mounted = useRef(true)
  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])
  const detail = useQuery({
    queryKey: ['upstream-account-detail', owner, account.id],
    queryFn: ({ signal }) => upstreamAccounts.detail(account.id, signal),
    enabled: canRead,
    retry: false,
    staleTime: 0,
    refetchOnMount: 'always',
    refetchInterval: (query) =>
      query.state.data?.account.qualityProbing
        ? 3_000
        : panel === 'usage'
          ? 15_000
          : false,
  })
  const current = detail.data?.account ?? account
  const personal = useQuery({
    queryKey: ['upstream-account-personal-info', owner, account.id],
    queryFn: ({ signal }) => upstreamAccounts.personalInfo(account.id, signal),
    enabled:
      canRead &&
      panel === 'profile' &&
      (current.capabilities.profile || current.capabilities.subscription),
    retry: false,
  })
  const credits = useQuery({
    queryKey: ['upstream-account-reset-credits', owner, account.id],
    queryFn: ({ signal }) => upstreamAccounts.resetCredits(account.id, signal),
    enabled: canRead && panel === 'reset' && current.capabilities.resetCredits,
    retry: false,
  })
  const ownsSession = () => {
    const session = useIdentitySession.getState().session
    return !!owner && session?.id === owner && session.audience === 'management'
  }
  const refresh = async () => {
    if (!ownsSession() || refreshing) return
    setRefreshing(true)
    try {
      if (panel === 'profile') await personal.refetch({ throwOnError: true })
      else if (
        panel === 'models' &&
        !(current.provider === 'gemini' && current.capabilities.quotaRefresh)
      ) {
        await upstreamAccounts.syncModels(account.id)
        await invalidateAccountQueries(client, owner)
      } else {
        if (!allows('provider_accounts.manage'))
          throw new Error(t('identity.errors.forbidden'))
        await upstreamAccounts.refreshQuota(account.id)
        if (ownsSession()) await invalidateAccountQueries(client, owner)
      }
    } catch (error) {
      if (ownsSession() && !(error instanceof ApiError && error.status === 401)) {
        toast.error(error instanceof Error ? error.message : t('auth.error'))
        if (current.provider === 'gemini' && (panel === 'models' || panel === 'usage')) {
          await invalidateAccountQueries(client, owner)
        }
      }
    } finally {
      if (ownsSession() && mounted.current) setRefreshing(false)
    }
  }
  const intentKey = resetIntentKey(owner, account.id)
  const pendingReset = resetIntents.get(intentKey)
  const consumeReset = async () => {
    if (!ownsSession() || !selectedReset || !owner) return
    let intent = resetIntents.get(intentKey)
    if (intent?.inFlight) return
    if (
      !allows('provider_accounts.manage') ||
      !current.capabilities.consumeResetCredit
    ) {
      toast.error(t('identity.errors.forbidden'))
      return
    }
    if (!intent) {
      if (resetIntents.size >= 100) {
        toast.error(t('accounts.resetIntentLimit'))
        return
      }
      intent = {
        command: {
          accountId: account.id,
          creditId: selectedReset.id,
          redeemRequestId: crypto.randomUUID(),
        },
        inFlight: false,
        uncertain: false,
      }
      resetIntents.set(intentKey, intent)
    }
    intent.inFlight = true
    publishResetIntents()
    let confirmed = false
    try {
      const result = await upstreamAccounts.consumeResetCredit(intent.command)
      if (!ownsSession()) return
      if (result.code !== 'reset' && result.code !== 'already_redeemed') {
        intent.uncertain = true
        if (mounted.current)
          setResetResult(typeof result.code === 'string' ? result.code : null)
        toast.error(t('accounts.resetUncertain'))
        return
      }
      confirmed = true
      resetIntents.delete(intentKey)
      if (mounted.current) {
        setSelectedReset(null)
        setResetResult(null)
      }
      toast.success(t('accounts.resetConfirmed'))
    } catch (error) {
      intent.uncertain = true
      if (ownsSession() && !(error instanceof ApiError && error.status === 401))
        toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      intent.inFlight = false
      publishResetIntents()
    }
    if (confirmed && ownsSession()) {
      // Cache refresh failure cannot change a confirmed provider result.
      await invalidateAccountQueries(client, owner).catch((error: unknown) => {
        if (ownsSession())
          toast.error(error instanceof Error ? error.message : t('auth.error'))
      })
    }
  }
  const canRefresh =
    canRead &&
    (panel === 'profile'
      ? current.capabilities.profile || current.capabilities.subscription
      : canManage && (panel === 'models' || current.capabilities.quotaRefresh))
  const error =
    panel === 'profile'
      ? personal.error
      : panel === 'reset'
        ? credits.error
        : null
  const isLoading =
    panel === 'profile'
      ? personal.isFetching
      : panel === 'reset'
        ? credits.isFetching
        : false
  const retry = () => {
    if (panel === 'profile') void personal.refetch()
    if (panel === 'reset') void credits.refetch()
  }
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <DialogContent
        fixedHeight
        className={`gap-0 overflow-hidden p-0 ${panel === 'usage' || panel === 'profile' || panel === 'models' ? 'sm:max-w-4xl' : 'sm:max-w-xl'}`}
        onOpenAutoFocus={(event) => {
          event.preventDefault()
          heading.current?.focus()
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          restoreFocus()
        }}
      >
        <DialogHeader className='shrink-0 border-b px-5 py-4 text-left'>
          <div className='flex flex-wrap items-center gap-3 pr-8'>
            <DialogTitle ref={heading} tabIndex={-1} className='outline-none'>
              {t(panel === 'models' ? 'upstreamAccounts.models' : `accounts.${panel}`)}
            </DialogTitle>
            {canManage && (
              <Button
                type='button'
                size='sm'
                variant='outline'
                disabled={probingDisabled || !!current.qualityProbing}
                onClick={() => onProbe(current)}
              >
                {current.qualityProbing ? (
                  <Loader2 aria-hidden='true' className='animate-spin' />
                ) : (
                  <Brain aria-hidden='true' />
                )}
                {t(
                  current.qualityProbing
                    ? 'upstreamAccounts.probing'
                    : 'upstreamAccounts.qualityProbe'
                )}
              </Button>
            )}
          </div>
          <DialogDescription className='sr-only'>
            {t('upstreamAccounts.details')} · {current.name}
          </DialogDescription>
        </DialogHeader>
        <div
          ref={body}
          className='min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain p-5'
          data-testid='account-detail-body'
        >
          {panel !== 'profile' && (
            <div className='flex min-w-0 flex-wrap items-center justify-between gap-3'>
              <AccountIdentity account={current} />
              <div className='flex min-w-0 flex-wrap items-start justify-end gap-2'>
                <AccountProvider account={current} />
                <AccountPlan account={current} />
                <AccountStatus account={current} />
              </div>
            </div>
          )}
          <div className='min-w-0 space-y-5'>
            {detail.error && (
              <RequestErrorToast
                message={detail.error.message}
                retry={() => void detail.refetch()}
              />
            )}
            {error && <RequestErrorToast message={error.message} retry={retry} />}
            {panel === 'reset' && credits.isLoading && <QueryState />}
            {panel === 'usage' &&
              (detail.data ? (
                <Usage account={detail.data.account} />
              ) : (
                <QueryState
                  error={detail.error}
                  retry={() => detail.refetch()}
                />
              ))}
            {panel === 'profile' && (
              <Profile
                account={current}
                data={personal.data}
                loading={personal.isFetching && !personal.data}
              />
            )}
            {panel === 'reset' && !credits.isLoading && (
              <ResetCredits
                account={current}
                data={credits.data}
                pending={pendingReset && {
                  creditId: pendingReset.command.creditId,
                  inFlight: pendingReset.inFlight,
                }}
                onSelect={(credit) => {
                  setSelectedReset(credit)
                  setResetResult(null)
                }}
                canManage={canManage}
              />
            )}
            {panel === 'models' && current.provider === 'gemini' && canRead && owner && (
              <GeminiGroupCatalog account={current} owner={owner} />
            )}
            {panel === 'models' && (
              <Models accountId={account.id} owner={owner} enabled={canRead} />
            )}
          </div>
        </div>
        <DialogFooter className='shrink-0 flex-row items-center justify-between gap-3 border-t bg-background px-5 py-3 sm:justify-between'>
          <span className='min-w-0 text-xs break-words text-muted-foreground'>
            {t('accounts.updated')}{' '}
            {f.date(current.quota.refreshedAt ?? current.updatedAt)}
          </span>
          <div className='flex shrink-0 gap-2'>
            <Button variant='outline' onClick={onClose}>
              {t('common.close')}
            </Button>
            {canRefresh && (
              <Button
                disabled={refreshing || isLoading}
                onClick={() => void refresh()}
                aria-label={t(
                  panel === 'profile'
                    ? 'accounts.refreshProfile'
                    : panel === 'models'
                      ? 'upstreamAccounts.refresh'
                      : 'accounts.refreshQuota'
                )}
              >
                <RefreshCw
                  className={`size-4 ${refreshing || isLoading ? 'animate-spin' : ''}`}
                  aria-hidden='true'
                />
                <span className='hidden sm:inline'>
                  {t(
                    panel === 'profile'
                      ? 'accounts.refreshProfile'
                      : panel === 'models'
                        ? 'upstreamAccounts.refresh'
                        : 'accounts.refreshQuota'
                  )}
                </span>
              </Button>
            )}
          </div>
        </DialogFooter>
      </DialogContent>
      <ConfirmDialog
        open={!!selectedReset}
        onOpenChange={(open) => {
          if (!open) setSelectedReset(null)
        }}
        title={t('accounts.resetConfirmTitle')}
        desc={
          <>
            <span>{t('accounts.resetConfirmDescription')}</span>
            <span className='mt-2 block break-words'>
              {selectedReset?.title ?? selectedReset?.id}
            </span>
            {pendingReset?.uncertain && (
              <span className='mt-2 block'>
                {t('accounts.resetUncertain')}
                {resetResult && (
                  <code className='mt-1 block break-all'>{resetResult}</code>
                )}
              </span>
            )}
          </>
        }
        confirmText={t(
          pendingReset?.uncertain
            ? 'upstreamAccounts.retry'
            : 'accounts.useReset'
        )}
        disabled={!canManage || !current.capabilities.consumeResetCredit}
        isLoading={pendingReset?.inFlight ?? false}
        handleConfirm={() => void consumeReset()}
      />
    </Dialog>
  )
}
