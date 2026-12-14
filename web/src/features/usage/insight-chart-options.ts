import type { ChartPalette } from '@/components/telemetry-chart'

export function formatDurationMs(value: number | null | undefined, locale: string) {
  if (value == null || !Number.isFinite(value)) return '—'
  if (value < 1_000) return `${Math.round(value)} ms`
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }).format(value / 1_000)} s`
}

export function formatCompact(value: number, locale: string) {
  if (!Number.isFinite(value)) return '0'
  if (Math.abs(value) >= 1_000_000) {
    return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(value / 1_000_000)}M`
  }
  if (Math.abs(value) >= 1_000) {
    return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(value / 1_000)}K`
  }
  return new Intl.NumberFormat(locale).format(Math.round(value))
}

export function formatPercent(value: number | null | undefined) {
  if (value == null || !Number.isFinite(value)) return '—'
  return `${(value * 100).toFixed(1)}%`
}

export function sharedLegend(palette: ChartPalette, data: string[]) {
  return {
    top: 0,
    right: 4,
    itemWidth: 8,
    itemHeight: 8,
    icon: 'circle',
    data,
    textStyle: { color: palette.text, fontSize: 11 },
  }
}

export function sharedXAxis(labels: string[], palette: ChartPalette) {
  return {
    type: 'category' as const,
    data: labels,
    axisLine: { show: false },
    axisTick: { show: false },
    axisLabel: { color: palette.text, fontSize: 10, hideOverlap: true },
  }
}

export function sharedYAxis(
  palette: ChartPalette,
  formatter: (value: number) => string,
  extra: { minInterval?: number; max?: number } = {}
) {
  return {
    type: 'value' as const,
    splitNumber: 3,
    max: null,
    ...extra,
    axisLine: { show: false },
    axisTick: { show: false },
    axisLabel: { color: palette.text, fontSize: 10, formatter },
    splitLine: { lineStyle: { color: palette.grid, width: 1 } },
  }
}
