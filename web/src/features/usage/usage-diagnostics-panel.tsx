import { useTranslation } from 'react-i18next'
import { CornerDownRight } from 'lucide-react'
import type { DiagnosticDimension, UsageDiagnostics } from '@/api/observability'
import { QueryState } from '@/components/query-state'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { formatUsd } from '@/lib/usd'
import { formatDurationMs, formatCompact, formatPercent } from './insight-chart-options'
import { InsightPanel } from './insight-panel'

export function UsageDiagnosticsPanel({ diagnostics, diagnosticsLoading, dimension, onDimensionChange }: {
  diagnostics: UsageDiagnostics | undefined
  diagnosticsLoading: boolean
  dimension: DiagnosticDimension
  onDimensionChange: (dimension: DiagnosticDimension) => void
}) {
  const { t, i18n } = useTranslation()

  const diagItems = diagnostics?.items ?? []
  const dimensions: { value: DiagnosticDimension; label: string }[] = [
    { value: 'model', label: t('usage.model') },
    { value: 'account', label: t('usage.account') },
    { value: 'apiKey', label: t('usage.credential') },
    { value: 'transport', label: t('usage.insights.transport') },
    { value: 'status', label: t('usage.status') },
  ]
  const activeDimLabel =
    dimensions.find((d) => d.value === dimension)?.label ?? t('usage.model')

  return (
    <InsightPanel
      title={t('usage.insights.diagnostics')}
      description={t('usage.insights.diagnosticsDescription', { dimension: activeDimLabel })}
      actions={(
        <Tabs className='min-w-0 max-w-full'
          value={dimension}
          onValueChange={(v) => onDimensionChange(v as DiagnosticDimension)}
        >
          <TabsList className='max-w-full flex-wrap justify-start'>
            {dimensions.map((item) => (
              <TabsTrigger
                key={item.value}
                value={item.value}
                className='min-h-10 px-2 text-xs sm:min-h-8'
              >
                {item.label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      )}
    >
      <div className='relative min-h-48 flex-1 overflow-hidden rounded-lg border border-border/60'>
        {diagItems.length > 0 ? (
          <Table key={dimension} containerClassName='absolute inset-0 h-full overflow-y-auto'>
            <TableHeader className='sticky top-0 z-10 bg-card'>
              <TableRow>
                <TableHead className='h-8 px-2.5 text-xs'>
                  {activeDimLabel}
                </TableHead>
                <TableHead className='h-8 px-2 text-right text-xs'>
                  {t('usage.requests')}
                </TableHead>
                <TableHead className='h-8 px-2 text-center text-xs'>
                  {t('usage.errorDetails')}
                </TableHead>
                <TableHead className='h-8 px-2 text-right text-xs'>
                  {t('usage.insights.performanceColumn')}
                </TableHead>
                <TableHead className='h-8 px-2.5 text-right text-xs'>
                  {t('usage.insights.costColumn')}
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {diagItems.map((item) => {
                const [primary, secondary] = item.name.includes(' -> ')
                  ? item.name.split(' -> ', 2)
                  : [item.name, null]
                return (
                  <TableRow key={item.key}>
                    <TableCell className='min-w-32 max-w-44 px-2.5 py-2'>
                      <div className='grid min-w-0 gap-0.5' title={item.name}>
                        <code className='truncate font-mono text-xs font-semibold text-foreground'>
                          {primary}
                        </code>
                        {secondary && (
                          <span className='flex min-w-0 items-center gap-1 text-[11px] text-muted-foreground'>
                            <CornerDownRight className='size-3 shrink-0 text-blue-500' />
                            <code className='truncate font-mono'>
                              {secondary}
                            </code>
                          </span>
                        )}
                      </div>
                    </TableCell>
                    <TableCell className='px-2 py-2 text-right font-mono leading-tight tabular-nums'>
                      <div className='text-xs font-bold text-foreground'>
                        {formatCompact(item.requestCount, i18n.language)}
                      </div>
                      <div className='text-[10px] text-muted-foreground'>
                        {formatPercent(item.requestShare)}
                      </div>
                    </TableCell>
                    <TableCell className='px-2 py-2 text-center font-mono text-xs font-bold tabular-nums'>
                      <span
                        className={
                          item.errorCount > 0
                            ? 'text-destructive'
                            : 'text-muted-foreground/60'
                        }
                      >
                        {item.errorCount}
                      </span>
                    </TableCell>
                    <TableCell className='px-2 py-2 text-right font-mono leading-tight tabular-nums'>
                      <div className='inline-flex items-baseline gap-1 text-xs'>
                        <span className='text-[10px] text-muted-foreground'>
                          TTFT
                        </span>
                        <strong className='font-bold text-blue-600 dark:text-blue-400'>
                          {formatDurationMs(
                            item.firstTokenP95Ms,
                            i18n.language
                          )}
                        </strong>
                      </div>
                      <div className='text-[10px] text-muted-foreground'>
                        P95{' '}
                        {formatDurationMs(item.latencyP95Ms, i18n.language)}
                      </div>
                    </TableCell>
                    <TableCell className='px-2.5 py-2 text-right font-mono text-xs font-bold text-emerald-600 tabular-nums dark:text-emerald-400'>
                      {item.estimatedCost
                        ? formatUsd(item.estimatedCost, i18n.language)
                        : '—'}
                    </TableCell>
                  </TableRow>
                )
              })}
            </TableBody>
          </Table>
        ) : (
          <div className='absolute inset-0 flex items-center justify-center text-xs text-muted-foreground'>
            {diagnosticsLoading ? <QueryState /> : t('usage.empty')}
          </div>
        )}
      </div>
    </InsightPanel>
  )
}
