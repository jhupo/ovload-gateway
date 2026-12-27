import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  ChevronDown,
  Cpu,
  Database,
  ListChecks,
  MemoryStick,
  Network,
  ScrollText,
  Workflow,
} from 'lucide-react'
import { Card } from '@/components/ui/card'
import { MetricContent } from '@/components/metric-card'
import { useTranslation } from 'react-i18next'
import { monitoringApi } from '@/api/monitoring'
import type { DashboardSummary } from '@/api/observability'
import { useIdentitySession } from '@/stores/identity-session'
import { useRecordFormat } from '@/hooks/use-record-format'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/ui/collapsible'
import { Progress } from '@/components/ui/progress'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { RequestErrorToast } from '@/components/request-error-toast'

export function SystemStatus({
  capacity,
  refetchInterval = 5000,
}: {
  capacity: DashboardSummary['capacityInfo'] | undefined
  refetchInterval?: number | false
}) {
  const { t, i18n } = useTranslation()
  const format = useRecordFormat()
  const unknown = '—'
  const owner = useIdentitySession((s) => s.session?.id)
  const [jobsOpen, setJobsOpen] = useState(false)
  const resources = useQuery({
    queryKey: ['monitoring-resources', owner],
    queryFn: ({ signal }) => monitoringApi.resources(signal),
    refetchInterval,
    refetchIntervalInBackground: false,
    retry: false,
  })
  const data = resources.data
  const memory = data?.process.memory
  const pct = (used: number | null | undefined, total: number | null | undefined) =>
    used != null && total != null && total > 0
      ? Math.min(100, Math.max(0, (used / total) * 100))
      : null
  const cpuPercent = data?.process.cpuPercent ?? null
  const memoryPercent = pct(memory?.used, memory?.total)
  const dbPercent = pct(data?.database.size, data?.database.max)
  const redisPercent = pct(data?.redis.connected, data?.redis.max)
  const concurrencyPercent = pct(capacity?.usedSlots, capacity?.totalSlots)
  const jobsPercent = pct(data?.process.jobs.running, data?.process.jobs.total)
  const tr = (key: string) => t(`monitoring.systemLogs.${key}`)
  const n = (value: number | null | undefined, digits = 1) =>
    value == null
      ? unknown
      : new Intl.NumberFormat(i18n.language, {
          maximumFractionDigits: digits,
        }).format(value)
  const formatPct = (value: number | null) =>
    value == null ? unknown : `${n(value, 1)}%`
  const load = data?.process.loadAvg
  const cores = data?.process.cpuCores
  const dbActive =
    data != null ? Math.max(0, data.database.size - data.database.idle) : null
  const values: Record<string, string> = {
    cpu: formatPct(cpuPercent),
    memory: formatPct(memoryPercent),
    database:
      dbPercent != null
        ? formatPct(dbPercent)
        : `${n(data?.database.size, 0)} / ${n(data?.database.max, 0)}`,
    redis:
      redisPercent != null
        ? formatPct(redisPercent)
        : `${n(data?.redis.connected, 0)} / ${n(data?.redis.max, 0)}`,
    concurrency:
      concurrencyPercent != null
        ? formatPct(concurrencyPercent)
        : n(capacity?.usedSlots, 0),
    jobs:
      jobsPercent != null
        ? formatPct(jobsPercent)
        : n(data?.process.jobs.total, 0),
  }
  const progressValues: Record<string, number | null> = {
    cpu: cpuPercent,
    memory: memoryPercent,
    database: dbPercent,
    redis: redisPercent,
    concurrency: concurrencyPercent,
    jobs: jobsPercent,
  }
  const details: Record<string, [string, string]> = {
    cpu: [
      load
        ? `${tr('cpuLoad')} ${n(load[0], 2)} · ${n(load[1], 2)}`
        : `${tr('resourceUsage')} ${formatPct(cpuPercent)}`,
      cores != null ? t('monitoring.systemLogs.cpuCores', { count: cores }) : '100%',
    ],
    memory: [
      `${n(memory?.used == null ? null : memory.used / 1073741824, 1)} GiB`,
      `${tr('memoryTotal')} ${n(memory?.total == null ? null : memory.total / 1073741824, 1)} GiB`,
    ],
    database: [
      `${tr('dbActive')} ${n(dbActive, 0)} · ${tr('poolSize')} ${n(data?.database.size, 0)}`,
      `${tr('resourceMax')} ${n(data?.database.max, 0)}`,
    ],
    redis: [
      `${tr('connections')} ${n(data?.redis.connected, 0)} · ${tr('redisBlocked')} ${n(data?.redis.blocked, 0)}`,
      `${tr('resourceMax')} ${n(data?.redis.max, 0)}`,
    ],
    concurrency: [
      `${tr('resourceActive')} ${n(capacity?.usedSlots, 0)}`,
      `${tr('resourceMax')} ${n(capacity?.totalSlots, 0)}`,
    ],
    jobs: [
      `${tr('jobsRunning')} ${n(data?.process.jobs.running, 0)} · ${tr('jobsFailed')} ${n(data?.process.jobs.failed, 0)}`,
      `${tr('resourceTotal')} ${n(data?.process.jobs.total, 0)}`,
    ],
  }
  const cards = [
    {
      key: 'cpu',
      icon: Cpu,
      tone: 'bg-blue-500/10 text-blue-600 dark:bg-blue-500/15 dark:text-blue-400',
    },
    {
      key: 'memory',
      icon: MemoryStick,
      tone: 'bg-violet-500/10 text-violet-600 dark:bg-violet-500/15 dark:text-violet-400',
    },
    {
      key: 'database',
      icon: Database,
      tone: 'bg-cyan-500/10 text-cyan-600 dark:bg-cyan-500/15 dark:text-cyan-400',
    },
    {
      key: 'redis',
      icon: Network,
      tone: 'bg-rose-500/10 text-rose-600 dark:bg-rose-500/15 dark:text-rose-400',
    },
    {
      key: 'concurrency',
      icon: Workflow,
      tone: 'bg-indigo-500/10 text-indigo-600 dark:bg-indigo-500/15 dark:text-indigo-400',
    },
    {
      key: 'jobs',
      icon: ListChecks,
      tone: 'bg-emerald-500/10 text-emerald-600 dark:bg-emerald-500/15 dark:text-emerald-400',
    },
  ]
  const logPipe = data?.process.logs
  const jobItems = data?.process.jobs.items ?? []

  return (
    <section
      data-testid='system-status'
      aria-labelledby='system-status-title'
      className='space-y-3'
    >
      <h2 id='system-status-title' className='sr-only'>
        {t('monitoring.systemStatus')}
      </h2>
      {resources.isError && (
        <RequestErrorToast
          message={resources.error.message}
          retry={() => void resources.refetch()}
        />
      )}
      <div className='grid grid-cols-2 gap-3 lg:grid-cols-3 xl:grid-cols-6'>
        {cards.map(({ key, icon: Icon, tone }) => (
          <Card
            key={key}
            effect='reveal'
            data-testid='system-card'
            className='min-h-28 min-w-0 gap-2.5 p-3 shadow-xs sm:p-4'
          >
            <dl className='min-w-0'>
              <MetricContent label={t(`monitoring.system.${key}`)} icon={<Icon />} iconClassName={tone} value={values[key]} />
            </dl>
            <Progress
              value={progressValues[key]}
              aria-label={t(`monitoring.system.${key}`)}
              className='h-1.5 bg-muted'
            />
            <div className='mt-auto flex items-center flex-wrap justify-between gap-1 text-[11px] text-muted-foreground tabular-nums'>
              <span className='min-w-0 wrap-anywhere'>{details[key][0]}</span>
              <span className='shrink-0'>{details[key][1]}</span>
            </div>
          </Card>
        ))}
      </div>

      {(logPipe || jobItems.length > 0) && (
        <Collapsible
          open={jobsOpen}
          onOpenChange={setJobsOpen}
          className='rounded-xl border border-border/70 bg-card'
        >
          <div className='flex flex-wrap items-center justify-between gap-3 px-4 py-2.5'>
            <div className='flex flex-wrap items-center gap-x-4 gap-y-1.5 text-xs text-muted-foreground tabular-nums'>
              <span className='flex items-center gap-1.5 font-medium text-foreground'>
                <ScrollText className='size-3.5 text-muted-foreground' />
                {t('monitoring.systemLogs.title')}
              </span>
              {logPipe && (
                <>
                  <span>
                    {tr('queue')}
                    : <strong className='text-foreground'>{n(logPipe.queued)}</strong>
                  </span>
                  <span>
                    {tr('written')}
                    : <strong className='text-foreground'>{n(logPipe.written)}</strong>
                  </span>
                  <span>
                    {tr('dropped')}
                    :{' '}
                    <strong
                      className={
                        logPipe.dropped > 0
                          ? 'text-destructive'
                          : 'text-foreground'
                      }
                    >
                      {n(logPipe.dropped)}
                    </strong>
                  </span>
                  <span>
                    {tr('failed')}
                    :{' '}
                    <strong
                      className={
                        logPipe.writeFailures > 0
                          ? 'text-destructive'
                          : 'text-foreground'
                      }
                    >
                      {n(logPipe.writeFailures)}
                    </strong>
                  </span>
                </>
              )}
            </div>
            {jobItems.length > 0 && (
              <CollapsibleTrigger asChild>
                <Button variant='ghost' size='sm' className='h-7 gap-1.5 text-xs'>
                  {t('monitoring.system.jobs')} ({jobItems.length})
                  <ChevronDown
                    className={`size-3.5 transition-transform ${jobsOpen ? 'rotate-180' : ''}`}
                  />
                </Button>
              </CollapsibleTrigger>
            )}
          </div>
          {jobItems.length > 0 && (
            <CollapsibleContent className='CollapsibleContent border-t'>
              <div className='max-h-72 overflow-y-auto sm:hidden'>
                <ul className='divide-y'>
                  {jobItems.map((job) => {
                    const m = job.id.match(
                      /kind:\s*([A-Za-z0-9_]+),\s*owner:\s*"([^"]+)"/
                    )
                    const label = m ? `${m[1]} · ${m[2]}` : job.id
                    const state = job.state.toLowerCase()
                    return (
                      <li
                        key={job.id}
                        className='space-y-1.5 px-3.5 py-2.5 text-xs'
                      >
                        <div className='flex items-center justify-between gap-2'>
                          <span
                            className='min-w-0 truncate font-mono font-medium text-foreground'
                            title={job.id}
                          >
                            {label}
                          </span>
                          <Badge
                            variant={
                              state === 'failed' || state === 'backingoff'
                                ? 'destructive'
                                : state === 'running'
                                  ? 'success'
                                  : 'secondary'
                            }
                            className='shrink-0 text-[10px]'
                          >
                            {job.state}
                          </Badge>
                        </div>
                        <div className='flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-muted-foreground tabular-nums'>
                          <span>
                            {tr('cycles')}{' '}
                            {n(job.cycles)}
                          </span>
                          <span
                            className={
                              job.failures > 0
                                ? 'font-medium text-destructive'
                                : ''
                            }
                          >
                            {tr('jobsFailed')} {n(job.failures)}
                          </span>
                          {job.lastSuccess && (
                            <span className='ms-auto'>
                              {format.date(job.lastSuccess)}
                            </span>
                          )}
                        </div>
                      </li>
                    )
                  })}
                </ul>
              </div>
              <div className='hidden max-h-64 overflow-auto sm:block'>
                <Table>
                  <TableHeader className='sticky top-0 z-10 bg-muted/40'>
                    <TableRow>
                      <TableHead className='h-9 text-xs'>{tr('worker')}</TableHead>
                      <TableHead className='h-9 text-xs'>
                        {t('usage.status')}
                      </TableHead>
                      <TableHead className='h-9 text-xs'>
                        {tr('cycles')}
                      </TableHead>
                      <TableHead className='h-9 text-xs'>
                        {tr('jobsFailed')}
                      </TableHead>
                      <TableHead className='h-9 text-xs'>
                        {tr('lastSuccess')}
                      </TableHead>
                      <TableHead className='h-9 text-xs'>
                        {tr('lastFailure')}
                      </TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {jobItems.map((job) => {
                      const m = job.id.match(
                        /kind:\s*([A-Za-z0-9_]+),\s*owner:\s*"([^"]+)"/
                      )
                      const label = m ? `${m[1]} · ${m[2]}` : job.id
                      const state = job.state.toLowerCase()
                      return (
                        <TableRow key={job.id}>
                          <TableCell
                            className='py-2 font-mono text-xs font-medium'
                            title={job.id}
                          >
                            {label}
                          </TableCell>
                          <TableCell className='py-2'>
                            <Badge
                              variant={
                                state === 'failed' || state === 'backingoff'
                                  ? 'destructive'
                                  : state === 'running'
                                    ? 'success'
                                    : 'secondary'
                              }
                              className='text-[11px]'
                            >
                              {job.state}
                            </Badge>
                          </TableCell>
                          <TableCell className='py-2 text-xs tabular-nums'>
                            {n(job.cycles)}
                          </TableCell>
                          <TableCell className='py-2 text-xs tabular-nums'>
                            <span
                              className={
                                job.failures > 0
                                  ? 'font-medium text-destructive'
                                  : ''
                              }
                            >
                              {n(job.failures)}
                            </span>
                          </TableCell>
                          <TableCell className='py-2 text-xs text-muted-foreground tabular-nums'>
                            {job.lastSuccess
                              ? format.date(job.lastSuccess)
                              : '—'}
                          </TableCell>
                          <TableCell className='py-2 text-xs text-muted-foreground tabular-nums'>
                            {job.lastFailure
                              ? format.date(job.lastFailure)
                              : '—'}
                          </TableCell>
                        </TableRow>
                      )
                    })}
                  </TableBody>
                </Table>
              </div>
            </CollapsibleContent>
          )}
        </Collapsible>
      )}
    </section>
  )
}
