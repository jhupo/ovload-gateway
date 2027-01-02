import { useState } from 'react'
import { ChevronDown } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { type AccountPersonalInfo, type UpstreamAccount } from '@/api/upstream-accounts'
import { Avatar, AvatarFallback, AvatarImage } from '@/components/ui/avatar'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/ui/collapsible'
import { Skeleton } from '@/components/ui/skeleton'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { RequestErrorToast } from '@/components/request-error-toast'
import { TokenCount } from '@/components/token-count'
import { AccountIdentity, AccountPlan, AccountStatus } from './presentation'
import { useAccountFormat } from './details-format'

export function Profile({
  account,
  data,
  loading,
}: {
  loading: boolean
  account: UpstreamAccount
  data: AccountPersonalInfo | undefined
}) {
  const { t, i18n } = useTranslation()
  const f = useAccountFormat()
  const [mode, setMode] = useState('daily')
  const profile = data?.profile
  const profileEmail = account.provider === 'gemini' ? profile?.username : null
  const summary = profile?.summary
  const insights = profile?.activityInsights
  const subscription = data?.subscription
  let cumulative = 0
  const weeks =
    profile?.activityCalendar?.weeks.map((week) => {
      const weekly = week.cells
        .filter((cell) => !cell.isFuture)
        .reduce((sum, cell) => sum + cell.tokens, 0)
      return {
        ...week,
        cells: week.cells.map((cell) => {
          if (!cell.isFuture) cumulative += cell.tokens
          return {
            ...cell,
            value:
              mode === 'weekly'
                ? weekly
                : mode === 'cumulative'
                  ? cumulative
                  : cell.tokens,
          }
        }),
      }
    }) ?? []
  const max = Math.max(
    1,
    ...weeks.flatMap((week) =>
      week.cells.filter((cell) => !cell.isFuture).map((cell) => cell.value)
    )
  )
  return (
    <div className='space-y-4'>
      {(data?.profileError || profile?.hasStatsError) && (
        <RequestErrorToast
          message={data?.profileError ?? t('accounts.incompleteEvidence')}
        />
      )}
      {data?.subscriptionError && (
        <RequestErrorToast message={data.subscriptionError} />
      )}
      {!account.capabilities.profile && !account.capabilities.subscription && (
        <Badge variant='secondary'>
          {t('featureAvailability.unavailable')}
        </Badge>
      )}
      <div className='grid items-center gap-4 rounded-lg bg-muted/30 p-4 xl:grid-cols-[minmax(180px,1fr)_3fr]'>
        <div className='flex min-w-0 items-center gap-3'>
          <Avatar className='size-12 text-lg font-medium' aria-hidden='true'>
            {account.capabilities.avatar && (
              <AvatarImage
                alt=''
                src={`/api/admin/accounts/profile-avatar?${new URLSearchParams({ accountId: account.id })}`}
              />
            )}
            <AvatarFallback>{(profile?.displayName || account.name).slice(0, 1)}</AvatarFallback>
          </Avatar>
          <div className='min-w-0'>
            <AccountIdentity
              account={profileEmail ? { ...account, email: profileEmail } : account}
            />
            {profile?.displayName && profile.displayName !== account.name && (
              <p className='break-words text-sm text-muted-foreground'>{profile.displayName}</p>
            )}
            <AccountPlan account={account} />
          </div>
        </div>
        <div className='grid grid-cols-2 gap-3 sm:grid-cols-5'>
          {(
            [
              [
                'totalTokens',
                <TokenCount
                  key='totalTokens'
                  value={summary?.totalTextTokens}
                />,
              ],
              [
                'peakTokens',
                <TokenCount key='peakTokens' value={summary?.peakTokens} />,
              ],
              [
                'longestChat',
                summary?.longestTaskDurationMs == null
                  ? f.unknown
                  : t('accounts.minutes', {
                      count: Math.round(summary.longestTaskDurationMs / 60_000),
                    }),
              ],
              [
                'currentStreak',
                summary?.currentStreakDays == null
                  ? f.unknown
                  : t('accounts.days', { count: summary.currentStreakDays }),
              ],
              [
                'longestStreak',
                summary?.longestStreakDays == null
                  ? f.unknown
                  : t('accounts.days', { count: summary.longestStreakDays }),
              ],
            ] as const
          ).map(([key, value]) => (
            <div key={key} className='min-w-0'>
              <div className='text-xs text-muted-foreground'>
                {t(`accounts.${key}`)}
              </div>
              <div className='mt-1 text-base font-semibold break-words tabular-nums'>
                {loading ? <Skeleton className='h-6 w-16' /> : value}
              </div>
            </div>
          ))}
        </div>
      </div>
      {subscription && (
        <section className='space-y-3'>
          {/* ai-design-check-ignore-next-line use-shared-looks -- Matches existing semantic section headings; no shared Heading component. */}
          <h3 className='text-sm font-semibold'>
            {t('accounts.subscription')}
          </h3>
          <div className='grid grid-cols-2 gap-4 rounded-lg border p-4 sm:grid-cols-4'>
            {[
              ['started', f.date(subscription?.startsAt)],
              ['ends', f.date(subscription?.expiresAt)],
              [
                'renewal',
                subscription?.willRenew == null
                  ? f.unknown
                  : t(
                      subscription.willRenew
                        ? 'accounts.autoRenew'
                        : 'accounts.manualRenew'
                    ),
              ],
              [
                'billing',
                [subscription?.billingPeriod, subscription?.billingCurrency]
                  .filter(Boolean)
                  .join(' · ') || f.unknown,
              ],
            ].map(([key, value]) => (
              <div key={key} className='min-w-0 text-xs'>
                <div className='text-muted-foreground'>
                  {t(`accounts.${key}`)}
                </div>
                <div className='mt-2 font-medium break-words'>{value}</div>
              </div>
            ))}
          </div>
        </section>
      )}
      <section className='space-y-4'>
        <div className='flex flex-wrap items-center justify-between gap-2'>
          {/* ai-design-check-ignore-next-line use-shared-looks -- Existing shadcn-admin semantic heading; this project has no Heading component. */}
          <h3 className='text-sm font-semibold'>{t('accounts.activity')}</h3>
          <Tabs value={mode} onValueChange={setMode}>
            <TabsList>
              {['daily', 'weekly', 'cumulative'].map((value) => (
                <TabsTrigger key={value} value={value} disabled={!weeks.length}>
                  {t(`accounts.activityModes.${value}`)}
                </TabsTrigger>
              ))}
            </TabsList>
          </Tabs>
        </div>
        <div
          className='overflow-x-auto rounded-lg border p-4'
          tabIndex={0}
          role='region'
          aria-label={t('accounts.activityCalendar')}
        >
          {loading ? (
            <Skeleton className='h-32 w-full' />
          ) : weeks.length ? (
            <div className='min-w-[652px]'>
              <div className='mb-2 grid auto-cols-fr grid-flow-col text-xs text-muted-foreground'>
                {weeks.map((week) => (
                  <span
                    key={week.key}
                    className='overflow-visible whitespace-nowrap'
                  >
                    {week.monthLabel
                      ? new Intl.DateTimeFormat(i18n.language, {
                          month: 'short',
                          timeZone: 'UTC',
                        }).format(
                          new Date(
                            `${week.cells.find((cell) => cell.date.endsWith('-01'))?.date ?? week.key}T00:00:00Z`
                          )
                        )
                      : ''}
                  </span>
                ))}
              </div>
              <div className='grid auto-cols-fr grid-flow-col gap-1'>
                {weeks.map((week) => (
                  <div key={week.key} className='grid grid-rows-7 gap-1'>
                    {week.cells.map((cell) => (
                      <span
                        key={cell.date}
                        tabIndex={0}
                        className={`aspect-square rounded-full transition-[filter,box-shadow,opacity] duration-150 hover:shadow-[0_0_0_2px_hsl(var(--ring)/0.45)] hover:brightness-125 focus-visible:outline-2 focus-visible:outline-ring ${cell.isFuture ? 'bg-muted' : 'bg-primary'}`}
                        style={
                          cell.isFuture
                            ? undefined
                            : {
                                opacity:
                                  cell.value === 0
                                    ? 0.07
                                    : 0.2 + 0.8 * (cell.value / max),
                              }
                        }
                        title={`${cell.date} · ${cell.isFuture ? f.unknown : `${f.number(cell.value)} Token`}`}
                      />
                    ))}
                  </div>
                ))}
              </div>
            </div>
          ) : (
            <div className='flex h-32 items-center justify-center text-sm text-muted-foreground'>
              {t('featureAvailability.unavailable')}
            </div>
          )}
        </div>
      </section>
      <div className='grid gap-6 sm:grid-cols-2'>
        <section>
          {/* ai-design-check-ignore-next-line use-shared-looks -- Existing shadcn-admin semantic heading; this project has no Heading component. */}
          <h3 className='mb-3 text-sm font-semibold'>
            {t('accounts.insights')}
          </h3>
          <dl className='space-y-3'>
            {[
              ['fast', f.percent(insights?.fastModePercent)],
              [
                'reasoningPreference',
                insights?.reasoningEffort
                  ? `${insights.reasoningEffort}${insights.reasoningEffortPercent == null ? '' : ` · ${f.percent(insights.reasoningEffortPercent)}`}`
                  : f.unknown,
              ],
              ['skillsExplored', f.number(insights?.skillsExplored)],
              ['skillsUsed', f.number(insights?.totalSkillsUsed)],
              ['threads', f.number(insights?.totalThreads)],
            ].map(([key, value]) => (
              <div className='flex justify-between gap-3 text-sm' key={key}>
                <dt className='text-muted-foreground'>
                  {t(`accounts.${key}`)}
                </dt>
                <dd className='text-right font-medium break-words tabular-nums'>
                  {value}
                </dd>
              </div>
            ))}
          </dl>
        </section>
        <section>
          {/* ai-design-check-ignore-next-line use-shared-looks -- Existing shadcn-admin semantic heading; this project has no Heading component. */}
          <h3 className='mb-3 text-sm font-semibold'>
            {t('accounts.plugins')}
          </h3>
          <div className='divide-y'>
            {insights?.invocations?.length ? (
              insights.invocations.map((entry, index) => (
                <div
                  key={`${entry.type}:${entry.pluginId ?? ''}:${entry.skillId ?? ''}:${index}`}
                  className='flex justify-between gap-3 py-2 text-xs'
                >
                  <span className='min-w-0 break-words'>
                    {entry.skillName ??
                      entry.pluginName ??
                      entry.skillId ??
                      entry.pluginId ??
                      f.unknown}
                  </span>
                  <span className='shrink-0 text-muted-foreground'>
                    {entry.usageCount == null
                      ? f.unknown
                      : t('accounts.runs', { count: entry.usageCount })}
                  </span>
                </div>
              ))
            ) : (
              <div className='text-sm text-muted-foreground'>
                {t(
                  insights?.invocations
                    ? 'common.no_data'
                    : 'featureAvailability.unavailable'
                )}
              </div>
            )}
          </div>
        </section>
      </div>
      <Collapsible className='border-t pt-2'>
        <CollapsibleTrigger asChild>
          <Button variant='ghost' className='w-full justify-between'>
            {t('accounts.identity')}
            <ChevronDown aria-hidden='true' />
          </Button>
        </CollapsibleTrigger>
        <CollapsibleContent className='space-y-4 pt-4'>
          <AccountStatus account={account} />
          <dl className='grid grid-cols-1 gap-4 sm:grid-cols-2'>
            {[
              ['email', account.email ?? f.unknown],
              ['accountId', account.id],
              ...(account.authenticationKind === 'oauth' ? [[
                'deviceOs',
                [account.clientOsPersona.mode === 'auto' && t('upstreamAccounts.os.auto'),
                  account.clientOsPersona.os && t(`upstreamAccounts.os.${account.clientOsPersona.os}`)]
                  .filter(Boolean).join(' · '),
              ]] : []),
              ...(account.qualityStatus?.lastProbeError && (!account.enabled || account.status === 'error' || account.qualityStatus.state === 'unknown')
                ? [['probe.lastProbeError', account.qualityStatus.lastProbeError]] : []),
              [
                'proxy',
                account.outboundProxyEndpoint ?? t('upstreamAccounts.direct'),
              ],
              [
                'groups',
                account.groups.map((group) => group.name).join(', ') ||
                  t('upstreamAccounts.none'),
              ],
              ['created', f.date(account.addedAt)],
              ['updated', f.date(account.updatedAt)],
              ['expires', f.date(account.accessTokenExpiresAt)],
              ['nextRefresh', account.nextRefreshAtDisplay ?? f.unknown],
              ['lastUsed', f.date(account.usage.lastUsedAt)],
            ].map(([key, value]) => (
              <div key={key} className='min-w-0 space-y-1'>
                <dt className='text-xs text-muted-foreground'>
                  {t(`upstreamAccounts.${key}`)}
                </dt>
                <dd className='text-sm break-all'>{value}</dd>
              </div>
            ))}
          </dl>
          {account.errorReason && (
            <div
              role='status'
              className='rounded-md border border-destructive/30 p-3 text-sm text-destructive'
            >
              <span>{t(`upstreamAccounts.errorReasons.${account.errorReason}`)}</span>
              {account.errorMessage && (
                <p className='mt-1 break-words'>{account.errorMessage}</p>
              )}
            </div>
          )}
        </CollapsibleContent>
      </Collapsible>
    </div>
  )
}
