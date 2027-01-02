import { type ReactNode, useEffect, useRef, useState } from 'react'
import { KeyRound, Link, Grid2X2, Info, Loader2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { UpstreamAccount } from '@/api/upstream-accounts'
import { accountProviderLabel } from '@/lib/upstream-platforms'
import { useSiteTimezone } from '@/hooks/use-site-timezone'
import { formatUsd } from '@/lib/usd'
import { cn } from '@/lib/utils'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Popover,
  PopoverAnchor,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover'
import { Progress } from '@/components/ui/progress'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { TokenCount } from '@/components/token-count'
import { UpstreamPlatformIcon } from '@/components/upstream-platform-icon'
import {
  orderedQuotaWindows,
  quotaDuration,
  quotaPoolGroups,
  quotaWindowPercent,
} from './quota-windows'

export function AccountIdentity({ account }: { account: UpstreamAccount }) {
  return (
    <div className='grid min-w-0 gap-0.5'>
      <div
        className='truncate text-sm leading-5 font-medium text-foreground'
        title={account.name}
      >
        {account.name}
      </div>
      {account.email && (
        <div
          className='truncate text-xs leading-4 text-muted-foreground'
          title={account.email}
        >
          {account.email}
        </div>
      )}
    </div>
  )
}

const planVariants = {
  free: 'neutral',
  go: 'success',
  plus: 'info',
  pro: 'premium',
  team: 'warning',
  business: 'warning',
  enterprise: 'success',
} as const
export function AccountPlan({
  account,
}: {
  account: Pick<
    UpstreamAccount,
    'planType' | 'planTypeDisplay' | 'authenticationKind'
  >
}) {
  const plan = account.planType?.toLocaleLowerCase('en-US') as
    | keyof typeof planVariants
    | undefined
  return (
    <Badge
      variant={
        account.authenticationKind === 'api_key'
          ? 'neutral'
          : plan
            ? (planVariants[plan] ?? 'secondary')
            : 'secondary'
      }
    >
      {account.authenticationKind === 'api_key'
        ? 'API'
        : account.planTypeDisplay}
    </Badge>
  )
}

const statusVariants = {
  normal: 'success',
  quota_exhausted: 'warning',
  rate_limited: 'warning',
  error: 'destructive',
  disabled: 'neutral',
} as const

export function canRecoverAccount(account: UpstreamAccount) {
  return account.status === 'frozen' || account.status === 'rate_limited' ||
    !!account.quota.rateLimitedUntil || account.quota.recoveryProbeRequired
}

const qualityVariants = {
  normal: 'success',
  suspected: 'warning',
  degraded: 'destructive',
} as const

export function AccountStatus({ account }: { account: UpstreamAccount }) {
  const { t, i18n } = useTranslation()
  const timezone = useSiteTimezone()
  const { quota, qualityStatus: quality } = account
  const terminal = account.status === 'error' || account.status === 'disabled'
  const status = !terminal && quota.rateLimitReason === 'capacity_freeze' ? 'frozen' : account.status
  const recovery = quota.rateLimitedUntil
    ? new Intl.DateTimeFormat(i18n.language, { dateStyle: 'short', timeStyle: 'short', timeZone: timezone })
        .format(new Date(quota.rateLimitedUntil))
    : quota.rateLimitRecoveryDisplay
  return (
    <div className='flex flex-col items-start gap-1'>
      <Badge variant={status === 'frozen' ? 'warning' : statusVariants[status as keyof typeof statusVariants] ?? 'neutral'}>
        <span aria-hidden='true' className='size-1.5 rounded-full bg-current' />
        {t(`upstreamAccounts.statuses.${status}`)}
      </Badge>
      {!terminal && account.qualityProbing && (
        <Badge variant='info'>
          <Loader2 aria-hidden='true' className='size-3 animate-spin' />
          {t('upstreamAccounts.probing')}
        </Badge>
      )}
      {!terminal && !account.qualityProbing && quality && quality.state !== 'unknown' && (
        <Popover>
          <PopoverTrigger asChild>
            <Badge asChild variant={qualityVariants[quality.state]}>
              <button type='button'>{t(`upstreamAccounts.qualityStates.${quality.state}`)}</button>
            </Badge>
          </PopoverTrigger>
          <PopoverContent align='start'>
            <dl className='grid gap-2 text-sm'>
              {[
                ['score', `${quality.score}/${quality.total}`],
                ['model', quality.model],
                ['reasoningTokens', quality.reasoningTokens?.toLocaleString(i18n.language)],
                ['checkedAt', quality.checkedAt && new Intl.DateTimeFormat(i18n.language, {
                  dateStyle: 'short', timeStyle: 'short', timeZone: timezone,
                }).format(new Date(quality.checkedAt))],
                ['lastProbeError', quality.lastProbeError],
              ].map(([key, value]) => value != null && (
                <div key={key} className='flex justify-between gap-3'>
                  <dt className='shrink-0 text-muted-foreground'>{t(`upstreamAccounts.probe.${key}`)}</dt>
                  <dd className='min-w-0 text-end break-all'>{value}</dd>
                </div>
              ))}
            </dl>
          </PopoverContent>
        </Popover>
      )}
      {status === 'error' && account.errorReason && (
        <span className='text-xs text-muted-foreground' title={account.errorMessage ?? undefined}>
          {t(`upstreamAccounts.errorReasons.${account.errorReason}`)}
        </span>
      )}
      {!terminal && recovery && <span className='text-xs text-muted-foreground'>{t('upstreamAccounts.recoveryAt', { date: recovery })}</span>}
      {!terminal && quota.recoveryProbeRequired && <span className='text-xs text-muted-foreground'>{t('upstreamAccounts.probeRequired')}</span>}
    </div>
  )
}

function quotaTone(value: number | null) {
  if (value !== null && value >= 100) return 'destructive'
  if (value !== null && value >= 75) return 'warning'
  return 'success'
}

function quotaNumberFormat(language: string) {
  return new Intl.NumberFormat(language, {
    style: 'percent',
    maximumFractionDigits: 1,
  })
}

const quotaTextTone = {
  destructive: 'text-destructive',
  warning: 'text-badge-warning-foreground',
  success: 'text-badge-success-foreground',
}

export function QuotaWindows({
  account,
  columns = false,
  inPopover = false,
}: {
  account: Pick<UpstreamAccount, 'quota'> & { provider?: string }
  columns?: boolean
  inPopover?: boolean
}) {
  const { t, i18n } = useTranslation()
  const percent = quotaNumberFormat(i18n.language)
  const windows = orderedQuotaWindows(account.quota.windows)
  if (!windows.length)
    return (
      <span className='text-xs text-muted-foreground'>
        {t('accounts.quotaUnavailable')}
      </span>
    )
  return (
    <div className={columns ? 'grid gap-3 sm:grid-cols-2' : 'space-y-3'}>
      {windows.map((window) => {
        const value = quotaWindowPercent(window.usedPercent)
        const duration = quotaDuration(window.windowSeconds)
        const tone = quotaTone(value)
        return (
          <div key={window.key} className='space-y-1.5'>
            <div className={cn(
              'flex items-center justify-between gap-2 tabular-nums',
              inPopover ? 'text-xs font-medium' : 'text-sm'
            )}>
              <span className='flex min-w-0 items-center gap-1.5'>
                {duration && (
                  <Badge variant='outline' className='h-4 shrink-0 px-1.5 font-mono text-[10px]'>
                    {duration}
                  </Badge>
                )}
                <span className='break-words'>{window.labelDisplay}</span>
              </span>
              <span className={cn('shrink-0 font-medium', value === null ? 'text-muted-foreground' : quotaTextTone[tone])}>
                {value === null ? '—' : percent.format(value / 100)}
              </span>
            </div>
            <Progress
              value={value}
              tone={tone}
              className={inPopover ? 'h-1.5' : 'h-2'}
              aria-label={`${window.labelDisplay} · ${t('accounts.used')}`}
              aria-valuetext={value === null ? t('upstreamAccounts.unknown') : undefined}
            />
            <div className='flex flex-wrap justify-between gap-x-2 text-[11px] text-muted-foreground tabular-nums'>
              <span>{t('accounts.resets')}</span>
              <span>{window.resetAtDisplay || '—'}</span>
            </div>
          </div>
        )
      })}
    </div>
  )
}

export function AccountCapacityButton({
  account,
  onOpen,
}: {
  account: UpstreamAccount
  onOpen: (account: UpstreamAccount) => void
}) {
  const { t, i18n } = useTranslation()
  const number = new Intl.NumberFormat(i18n.language)
  const unknown = t('upstreamAccounts.unknown')
  const { usedSlots, totalSlots } = account.capacity
  return (
    <Button
      type='button'
      variant='ghost'
      size='sm'
      className='h-6 gap-1 px-1 text-xs font-normal text-muted-foreground tabular-nums'
      aria-label={`${t('upstreamAccounts.concurrencyDetails')}: ${account.name}`}
      onClick={(event) => {
        event.stopPropagation()
        onOpen(account)
      }}
    >
      <Grid2X2 className='size-3' aria-hidden='true' />
      {usedSlots === null ? unknown : number.format(usedSlots)} /{' '}
      {totalSlots === null
        ? t('upstreamAccounts.unlimited')
        : number.format(totalSlots)}
    </Button>
  )
}

export function AccountQuotaCell({
  account,
  capacity,
  side = 'right',
}: {
  account: Pick<UpstreamAccount, 'quota' | 'authenticationKind'> & {
    provider?: string
  }
  capacity?: ReactNode
  side?: 'right' | 'bottom'
}) {
  const { t, i18n } = useTranslation()
  const [preview, setPreview] = useState<'hover' | 'pinned' | null>(null)
  const closeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)

  useEffect(() => () => clearTimeout(closeTimer.current), [])

  const groups = quotaPoolGroups(account.provider ?? '', account.quota.windows)
  const primaryGroup =
    groups.find((g) => g.id === 'gemini') ?? groups[0] ?? null
  if (account.authenticationKind !== 'oauth' || !primaryGroup) {
    return (
      <div className='flex min-h-8 items-center justify-between gap-2'>
        <span className='text-xs text-muted-foreground' aria-hidden='true'>
          &mdash;
        </span>
        <span className='sr-only'>{t('accounts.quotaUnavailable')}</span>
        {capacity}
      </div>
    )
  }

  const extraPools = groups.filter((g) => g.id !== primaryGroup.id)
  const percent = quotaNumberFormat(i18n.language)
  const closeOnLeave = () => {
    clearTimeout(closeTimer.current)
    closeTimer.current = setTimeout(() => {
      setPreview((current) => (current === 'hover' ? null : current))
    }, 180)
  }
  const title = primaryGroup.label || t('upstreamAccounts.sharedQuota')
  const otherLabels = extraPools
    .map((group) => group.label || t('upstreamAccounts.sharedQuota'))
    .join(', ')

  return (
    <Popover
      open={preview !== null}
      onOpenChange={(open) => setPreview(open ? 'pinned' : null)}
    >
      <PopoverAnchor asChild>
        <div
          className='space-y-1.5 py-0.5 text-xs'
          onPointerEnter={(event) => {
            if (event.pointerType === 'mouse') {
              clearTimeout(closeTimer.current)
              setPreview((current) => current ?? 'hover')
            }
          }}
          onPointerLeave={closeOnLeave}
        >
          <PopoverTrigger asChild>
            <button
              type='button'
              aria-label={otherLabels ? `${title}, ${otherLabels}` : title}
              className='block w-full space-y-1.5 rounded-sm text-left focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none'
              onClick={(event) => {
                if (preview === 'hover') {
                  event.preventDefault()
                  setPreview('pinned')
                }
              }}
            >
              {(primaryGroup.label || extraPools.length > 0) && (
                <div className='flex items-center justify-between gap-1 text-[11px] text-muted-foreground'>
                  <div className='flex min-w-0 items-center gap-1'>
                    <span className='truncate font-medium text-foreground/80'>
                      {title}
                    </span>
                    {extraPools.length > 0 && (
                      <Badge
                        variant='secondary'
                        title={otherLabels}
                        className='block h-4 truncate px-1 text-[10px] font-normal'
                      >
                        +{otherLabels}
                      </Badge>
                    )}
                  </div>
                </div>
              )}
              <div className='space-y-1'>
                {primaryGroup.slots.slice(0, 2).map((slot) => {
                  const value = quotaWindowPercent(slot.window?.usedPercent)
                  const tone = quotaTone(value)
                  return (
                    <div
                      key={slot.window?.key ?? slot.duration}
                      className='grid grid-cols-[1.5rem_minmax(0,1fr)_2.5rem] items-center gap-1.5 tabular-nums'
                    >
                      <span className='font-mono text-[10px] font-medium text-muted-foreground'>
                        {slot.duration || '—'}
                      </span>
                      <Progress
                        value={value}
                        tone={tone}
                        aria-label={slot.window?.labelDisplay ?? `${title} ${slot.duration}`}
                        aria-valuetext={value === null ? t('upstreamAccounts.unknown') : undefined}
                        className='h-1.5'
                      />
                      <span
                        className={cn(
                          'text-right text-[11px] font-medium',
                          value === null
                            ? 'text-muted-foreground'
                            : quotaTextTone[tone]
                        )}
                      >
                        {value === null ? '—' : percent.format(value / 100)}
                      </span>
                    </div>
                  )
                })}
              </div>
            </button>
          </PopoverTrigger>
          {capacity}
        </div>
      </PopoverAnchor>
      <PopoverContent
        side={side}
        sideOffset={10}
        align='center'
        collisionPadding={12}
        aria-label={title}
        className='w-80 max-w-[calc(100vw-1.5rem)] overflow-hidden rounded-lg p-0 shadow-lg'
        onOpenAutoFocus={(event) => event.preventDefault()}
        onCloseAutoFocus={(event) => event.preventDefault()}
        onPointerEnter={() => clearTimeout(closeTimer.current)}
        onPointerLeave={closeOnLeave}
      >
        <div className='border-b bg-muted/50 px-3.5 py-2 text-xs font-semibold'>
          {t('upstreamAccounts.quotaWindow')}
        </div>
        <div className='max-h-80 overflow-y-auto p-3.5'>
          <QuotaWindows account={account} inPopover />
        </div>
      </PopoverContent>
    </Popover>
  )
}

export function AccountProvider({
  account,
}: {
  account: Pick<UpstreamAccount, 'provider' | 'authenticationKind'>
}) {
  const label = accountProviderLabel(account.provider)
  const method =
    account.authenticationKind === 'api_key'
      ? 'API Key'
      : account.authenticationKind === 'oauth'
        ? 'OAuth'
        : account.authenticationKind
  const AuthIcon = account.authenticationKind === 'oauth' ? Link : KeyRound
  return (
    <div className='flex items-center gap-2'>
      <Tooltip>
        <TooltipTrigger asChild>
          <Badge
            variant='secondary'
            size='icon'
            tabIndex={0}
            role='img'
            aria-label={label}
          >
            <UpstreamPlatformIcon provider={account.provider} />
          </Badge>
        </TooltipTrigger>
        <TooltipContent>{label}</TooltipContent>
      </Tooltip>
      <Tooltip>
        <TooltipTrigger asChild>
          <Badge
            variant='secondary'
            size='icon'
            tabIndex={0}
            role='img'
            aria-label={method}
          >
            <AuthIcon aria-hidden='true' />
          </Badge>
        </TooltipTrigger>
        <TooltipContent>{method}</TooltipContent>
      </Tooltip>
    </div>
  )
}
export function QuotaSummary({
  account,
  horizontal = false,
}: {
  account: UpstreamAccount
  horizontal?: boolean
}) {
  const { t, i18n } = useTranslation()
  const number = (value: number | null) =>
    value == null ? '—' : new Intl.NumberFormat(i18n.language).format(value)
  const usd = account.usage.costs.find(
    (cost) => cost.currency === 'USD'
  )?.estimatedAmount
  const money = (value: string | null | undefined) =>
    formatUsd(value, i18n.language)
  return (
    <dl
      className={
        horizontal
          ? 'grid grid-cols-2 gap-4 text-left text-sm tabular-nums sm:grid-cols-4'
          : 'grid grid-cols-[auto_1fr] gap-x-2 gap-y-1 text-left text-xs tabular-nums'
      }
    >
      {(
        [
          [
            t('upstreamAccounts.requestTotal'),
            number(account.usage.requestCount),
          ],
          [
            'Token',
            <TokenCount
              key='tokens'
              value={
                account.usage.totalTokens ??
                (account.usage.requestCount === 0 ? 0 : null)
              }
            />,
          ],
          [
            t('upstreamAccounts.accountCharge'),
            <AccountCost
              key='cost'
              value={usd ?? (account.usage.requestCount === 0 ? '0' : null)}
              coverage={account.usage}
            />,
          ],
          [
            t('upstreamAccounts.userCharge'),
            money(account.usage.retailChargeUsd),
          ],
        ] as const
      ).map(([label, value]) => (
        <div
          className={horizontal ? 'min-w-0 space-y-2' : 'contents'}
          key={label}
        >
          <dt className='text-muted-foreground'>
            {label}
            {horizontal ? '' : ':'}
          </dt>
          <dd className={horizontal ? 'font-medium break-all' : undefined}>
            {value}
          </dd>
        </div>
      ))}
    </dl>
  )
}

export function AccountCost({
  value,
  coverage,
}: {
  value: string | null | undefined
  coverage: {
    costEstimateStatus: string
    knownCostCount?: number | null
    unknownCostCount?: number | null
  }
}) {
  const { t, i18n } = useTranslation()
  const partial = coverage.costEstimateStatus === 'partial'
  const message =
    coverage.unknownCostCount == null || coverage.knownCostCount == null
      ? t('accounts.partialCostHint')
      : t('accounts.partialCostDetails', {
          known: coverage.knownCostCount,
          missing: coverage.unknownCostCount,
        })
  return (
    <span className='inline-flex items-center gap-1 whitespace-nowrap'>
      {formatUsd(value, i18n.language)}
      {partial && (
        <Tooltip>
          <TooltipTrigger asChild>
            <span
              tabIndex={0}
              role='img'
              aria-label={message}
              className='inline-flex rounded-sm text-muted-foreground focus-visible:outline-2 focus-visible:outline-ring'
            >
              <Info className='size-3' aria-hidden='true' />
            </span>
          </TooltipTrigger>
          <TooltipContent>{message}</TooltipContent>
        </Tooltip>
      )}
    </span>
  )
}

export function AccountGroups({ account }: { account: UpstreamAccount }) {
  const { t } = useTranslation()
  const groups = account.groups
  if (!groups.length)
    return (
      <span className='text-xs text-muted-foreground'>
        {t('accounts.noGroup')}
      </span>
    )
  return (
    <div className='min-w-0 space-y-1'>
      {groups.slice(0, 2).map((group, index) => (
        <div key={group.id} className='flex min-w-0 items-center gap-1'>
          <Badge
            variant='outline'
            className='max-w-full min-w-0'
            title={group.name}
          >
            <span className='truncate'>{group.name}</span>
          </Badge>
          {index === 1 && groups.length > 2 && (
            <Popover>
              <PopoverTrigger asChild>
                <Button
                  variant='outline'
                  size='sm'
                  className='shrink-0'
                  aria-label={t('accounts.allGroupsFor', {
                    name: account.name,
                    count: groups.length,
                  })}
                >
                  +{groups.length - 2}
                </Button>
              </PopoverTrigger>
              <PopoverContent
                align='start'
                className='w-64 max-w-[calc(100vw-2rem)] p-3'
              >
                <div className='mb-2 text-xs font-medium'>
                  {t('accounts.groupCount', { count: groups.length })}
                </div>
                <ul
                  className='max-h-44 space-y-1 overflow-y-auto overscroll-contain'
                  aria-label={t('accounts.group')}
                >
                  {groups.map((item) => (
                    <li
                      key={item.id}
                      className='rounded-md bg-muted/40 px-2 py-2 text-xs break-words'
                    >
                      {item.name}
                    </li>
                  ))}
                </ul>
              </PopoverContent>
            </Popover>
          )}
        </div>
      ))}
    </div>
  )
}
