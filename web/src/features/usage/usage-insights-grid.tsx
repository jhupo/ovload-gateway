import { useTranslation } from 'react-i18next'
import type { DiagnosticDimension, UsageDiagnostics, UsageInsightsOverview } from '@/api/observability'
import { UsageCostPanel } from './usage-cost-panel'
import { UsageDiagnosticsPanel } from './usage-diagnostics-panel'
import { UsageHealthPanel } from './usage-health-panel'
import { UsagePerformancePanel } from './usage-performance-panel'

export function UsageInsightsGrid({
  overview,
  overviewLoading,
  diagnostics,
  diagnosticsLoading,
  dimension,
  onDimensionChange,
}: {
  overview: UsageInsightsOverview | undefined
  overviewLoading: boolean
  diagnostics: UsageDiagnostics | undefined
  diagnosticsLoading: boolean
  dimension: DiagnosticDimension
  onDimensionChange: (dimension: DiagnosticDimension) => void
}) {
  const { t } = useTranslation()
  return (
    <section
      aria-label={t('usage.insights.analytics')}
      className='grid grid-cols-1 gap-3 xl:grid-cols-2'
    >
      <UsageHealthPanel overview={overview} overviewLoading={overviewLoading} />
      <UsageDiagnosticsPanel
        diagnostics={diagnostics}
        diagnosticsLoading={diagnosticsLoading}
        dimension={dimension}
        onDimensionChange={onDimensionChange}
      />
      <UsagePerformancePanel perf={overview?.performance} overviewLoading={overviewLoading} />
      <UsageCostPanel
        cost={overview?.cost}
        successRequests={overview?.health?.successRequests ?? 0}
        overviewLoading={overviewLoading}
      />
    </section>
  )
}
