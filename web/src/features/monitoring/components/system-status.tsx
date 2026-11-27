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
import { motion } from 'motion/react'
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
}: {
  capacity: DashboardSummary['capacityInfo'] | undefined
}) {
  const { t, i18n } = useTranslation()
  const format = useRecordFormat()
  const unknown = '—'
  const owner = useIdentitySession((s) => s.session?.id)
  const [jobsOpen, setJobsOpen] = useState(false)
  const resources = useQuery({
    queryKey: ['monitoring-resources', owner],
    queryFn: ({ signal }) => monitoringApi.resources(signal),
    refetchInterval: 15000,
    retry: false,
  })
  const data = resources.data
  const memory = data?.process.memory
  const memoryPercent =
    memory?.total && memory.used != null
      ? (memory.used / memory.total) * 100
      : null
  const tr = (key: string) => t(`monitoring.systemLogs.${key}`)
  const n = (value: number | null | undefined) =>
    value == null
      ? unknown
      : new Intl.NumberFormat(i18n.language, {
          maximumFractionDigits: 1,
        }).format(value)
  const values: Record<string, string> = {
    cpu:
      data?.process.cpuPercent == null
        ? unknown
        : `${n(data.process.cpuPercent)}%`,
    memory: memoryPercent == null ? unknown : `${n(memoryPercent)}%`,
    database: `${n(data?.database.size)} / ${n(data?.database.max)}`,
    redis: `${n(data?.redis.connected)} / ${n(data?.redis.max)}`,
    concurrency: n(capacity?.usedSlots),
    jobs: n(data?.process.jobs.total),
  }
  const details: Record<string, string[]> = {
    cpu: [`${t('monitoring.system.cpu')}`],
    memory: [
      `${n(memory?.used == null ? null : memory.used / 1073741824)} / ${n(memory?.total == null ? null : memory.total / 1073741824)} GiB`,
    ],
    database: [
      `${tr('dbActive')} ${n(data ? data.database.size - data.database.idle : null)}`,
      `${tr('dbIdle')} ${n(data?.database.idle)}`,
    ],
    redis: [`${tr('redisBlocked')} ${n(data?.redis.blocked)}`],
    concurrency: [
      `${t('adminObservability.slotsAvailable')} ${n(capacity?.availableSlots)} / ${n(capacity?.totalSlots)}`,
    ],
    jobs: [
      `${tr('jobsRunning')} ${n(data?.process.jobs.running)}`,
      `${tr('jobsFailed')} ${n(data?.process.jobs.failed)}`,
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
        {cards.map(({ key, icon: Icon, tone }, idx) => (
          <motion.article
            key={key}
            data-testid='system-card'
            initial={{ opacity: 0, y: 10 }}
            animate={{ opacity: 1, y: 0 }}
            transition={{ duration: 0.24, delay: idx * 0.035, ease: [0.22, 1, 0.36, 1] }}
            className='group flex min-h-28 min-w-0 flex-col rounded-xl border border-border/70 bg-card p-3.5 shadow-xs transition-all duration-200 hover:-translate-y-0.5 hover:border-border hover:shadow-md'
          >
            <div className='flex items-center gap-2 text-xs font-medium text-muted-foreground'>
              <span
                className={`flex size-6 shrink-0 items-center justify-center rounded-md transition-transform duration-200 group-hover:scale-105 ${tone}`}
              >
                <Icon aria-hidden className='size-3.5' />
              </span>
              <h3 className='min-w-0 truncate'>
                {t(`monitoring.system.${key}`)}
              </h3>
            </div>
            <div className='mt-2.5 font-mono text-xl leading-none font-bold tracking-tight tabular-nums'>
              {values[key]}
            </div>
            {(key === 'cpu' || key === 'memory') && (
              <Progress
                value={
                  (key === 'cpu' ? data?.process.cpuPercent : memoryPercent) ??
                  null
                }
                aria-label={t(`monitoring.system.${key}`)}
                className='mt-2.5 h-1.5 bg-muted'
              />
            )}
            <div className='mt-auto flex items-center justify-between gap-2 border-t pt-2 text-[11px] whitespace-nowrap text-muted-foreground tabular-nums'>
              {details[key].map((line) => (
                <span key={line} className='truncate'>
                  {line}
                </span>
              ))}
            </div>
          </motion.article>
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
                    {t('monitoring.systemLogs.pipeQueued', {
                      defaultValue: '队列',
                    })}
                    : <strong className='text-foreground'>{n(logPipe.queued)}</strong>
                  </span>
                  <span>
                    {t('monitoring.systemLogs.pipeWritten', {
                      defaultValue: '已写',
                    })}
                    : <strong className='text-foreground'>{n(logPipe.written)}</strong>
                  </span>
                  <span>
                    {t('monitoring.systemLogs.pipeDropped', {
                      defaultValue: '丢弃',
                    })}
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
                    {t('monitoring.systemLogs.pipeFailed', {
                      defaultValue: '失败',
                    })}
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
              <div className='max-h-64 overflow-auto'>
                <Table>
                  <TableHeader className='sticky top-0 z-10 bg-muted/40'>
                    <TableRow>
                      <TableHead className='h-9 text-xs'>Worker</TableHead>
                      <TableHead className='h-9 text-xs'>
                        {t('usage.status')}
                      </TableHead>
                      <TableHead className='h-9 text-xs'>
                        {t('monitoring.systemLogs.cycles', {
                          defaultValue: '周期数',
                        })}
                      </TableHead>
                      <TableHead className='h-9 text-xs'>
                        {tr('jobsFailed')}
                      </TableHead>
                      <TableHead className='h-9 text-xs'>
                        {t('monitoring.systemLogs.lastSuccess', {
                          defaultValue: '最近成功',
                        })}
                      </TableHead>
                      <TableHead className='h-9 text-xs'>
                        {t('monitoring.systemLogs.lastFailure', {
                          defaultValue: '最近失败',
                        })}
                      </TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {jobItems.map((job) => (
                      <TableRow key={job.id}>
                        <TableCell className='py-2 font-mono text-xs font-medium'>
                          {job.id}
                        </TableCell>
                        <TableCell className='py-2'>
                          <Badge
                            variant={
                              job.state === 'failed'
                                ? 'destructive'
                                : job.state === 'running'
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
                              job.failures > 0 ? 'font-medium text-destructive' : ''
                            }
                          >
                            {n(job.failures)}
                          </span>
                        </TableCell>
                        <TableCell className='py-2 text-xs text-muted-foreground tabular-nums'>
                          {job.lastSuccess ? format.date(job.lastSuccess) : '—'}
                        </TableCell>
                        <TableCell className='py-2 text-xs text-muted-foreground tabular-nums'>
                          {job.lastFailure ? format.date(job.lastFailure) : '—'}
                        </TableCell>
                      </TableRow>
                    ))}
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
