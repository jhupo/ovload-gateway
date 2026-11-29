import { useEffect, useEffectEvent, useRef, useState } from 'react'
import type { EChartsCoreOption, EChartsType } from 'echarts/core'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'

export type ChartPalette = {
  colors: string[]
  text: string
  grid: string
  surface: string
}

function extractSeriesSummary(series: unknown): unknown {
  if (!Array.isArray(series)) return null
  return series.map((item) => {
    if (typeof item !== 'object' || item === null) return item
    const record = item as Record<string, unknown>
    return {
      id: record.id,
      name: record.name,
      type: record.type,
      stack: record.stack,
      data: record.data,
    }
  })
}

function hasMeaningfulData(series: unknown): boolean {
  if (!Array.isArray(series)) return false
  return series.some((item) => {
    if (typeof item !== 'object' || item === null) return false
    const data = (item as Record<string, unknown>).data
    if (!Array.isArray(data) || data.length === 0) return false
    return data.some((point) => {
      if (typeof point === 'number') return Number.isFinite(point) && point !== 0
      if (typeof point === 'object' && point !== null) {
        const val = (point as Record<string, unknown>).value
        if (typeof val === 'number') return Number.isFinite(val) && val !== 0
        return val !== null && val !== undefined
      }
      return point !== null && point !== undefined
    })
  })
}

function buildChartSignature(
  configuration: EChartsCoreOption,
  palette: ChartPalette
): string {
  try {
    return JSON.stringify({
      palette,
      xAxis: configuration.xAxis,
      series: extractSeriesSummary(configuration.series),
    })
  } catch {
    return String(Date.now())
  }
}

export function TelemetryChart({
  option,
  label,
  className = 'h-64',
  deferMs = 0,
  updateDuration = 400,
}: {
  option: (palette: ChartPalette) => EChartsCoreOption
  label: string
  className?: string
  deferMs?: number
  updateDuration?: number
}) {
  const { t } = useTranslation()
  const container = useRef<HTMLDivElement>(null)
  const instance = useRef<EChartsType | null>(null)
  const previousSeriesIds = useRef<string[] | null>(null)
  const hasRendered = useRef(false)
  const hasPopulated = useRef(false)
  const lastSignature = useRef<string | null>(null)
  const [loadFailed, setLoadFailed] = useState(false)
  const [retryCount, setRetryCount] = useState(0)

  const render = useEffectEvent((animate = true, force = false) => {
    const chart = instance.current
    if (!chart) return

    const styles = getComputedStyle(document.documentElement)
    const token = (name: string) =>
      styles.getPropertyValue(`--telemetry-${name}`).trim()
    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches
    const shouldAnimate = animate && !reduced
    const palette: ChartPalette = {
      colors: ['1', '2', '3', '4', '5', '6', '7'].map(token),
      text: token('text'),
      grid: token('grid'),
      surface: token('surface'),
    }
    const configuration = option(palette)
    const signature = buildChartSignature(configuration, palette)
    if (!force && signature === lastSignature.current) return

    const populated = hasMeaningfulData(configuration.series)
    const playInitialDraw =
      !hasRendered.current || (!hasPopulated.current && populated)
    const seriesIds = Array.isArray(configuration.series)
      ? configuration.series.map((series, index) =>
          typeof series === 'object' && series !== null && 'id' in series
            ? String(series.id ?? index)
            : String(index)
        )
      : []
    const seriesShapeChanged =
      previousSeriesIds.current !== null &&
      (seriesIds.length !== previousSeriesIds.current.length ||
        seriesIds.some(
          (id, index) => id !== previousSeriesIds.current?.[index]
        ))
    previousSeriesIds.current = seriesIds
    lastSignature.current = signature

    const shouldResetForDraw =
      shouldAnimate && hasRendered.current && !hasPopulated.current && populated

    chart.setOption(
      {
        ...configuration,
        series: Array.isArray(configuration.series)
          ? configuration.series.map((series) => ({
              ...series,
              animation: shouldAnimate,
              animationDuration: shouldAnimate
                ? playInitialDraw
                  ? 900
                  : 480
                : 0,
              animationEasing: 'cubicOut',
              stateAnimation: {
                duration: shouldAnimate ? 180 : 0,
                easing: 'cubicOut',
              },
            }))
          : configuration.series,
        animation: shouldAnimate,
        animationDuration: shouldAnimate ? (playInitialDraw ? 900 : 480) : 0,
        animationDurationUpdate: shouldAnimate ? updateDuration : 0,
        animationEasing: 'cubicOut',
        animationEasingUpdate: 'cubicInOut',
        animationDelay: (index: number) =>
          shouldAnimate
            ? playInitialDraw
              ? Math.min(index * 16, 220)
              : 0
            : 0,
        animationDelayUpdate: (index: number) => Math.min(index * 12, 140),
        textStyle: { fontFamily: 'Inter, "Noto Sans SC", sans-serif' },
      },
      shouldResetForDraw
        ? { notMerge: true }
        : seriesShapeChanged
          ? { replaceMerge: ['series'] }
          : undefined
    )
    hasRendered.current = true
    if (populated) hasPopulated.current = true
  })

  useEffect(() => {
    if (!container.current) return
    const element = container.current
    let disposed = false
    let resize: ResizeObserver | undefined
    let theme: MutationObserver | undefined
    let motion: MediaQueryList | undefined
    let frame: number | undefined
    const refreshWithoutMotion = () => render(false, true)
    const timer = window.setTimeout(() => {
      frame = requestAnimationFrame(() => {
        void import('./telemetry-chart-runtime')
          .then(({ createTelemetryChart }) => {
            if (disposed) return
            const chart = createTelemetryChart(element)
            instance.current = chart
            motion = matchMedia('(prefers-reduced-motion: reduce)')
            resize = new ResizeObserver(() => {
              if (
                element.clientWidth !== chart.getWidth() ||
                element.clientHeight !== chart.getHeight()
              )
                chart.resize()
            })
            resize.observe(element)
            theme = new MutationObserver(refreshWithoutMotion)
            theme.observe(document.documentElement, {
              attributes: true,
              attributeFilter: ['class'],
            })
            motion.addEventListener('change', refreshWithoutMotion)
            setLoadFailed(false)
            render(true, true)
            element.dataset.ready = 'true'
          })
          .catch(() => {
            if (!disposed) setLoadFailed(true)
          })
      })
    }, deferMs)
    return () => {
      disposed = true
      clearTimeout(timer)
      if (frame !== undefined) cancelAnimationFrame(frame)
      resize?.disconnect()
      theme?.disconnect()
      motion?.removeEventListener('change', refreshWithoutMotion)
      instance.current?.dispose()
      instance.current = null
      hasRendered.current = false
      hasPopulated.current = false
      lastSignature.current = null
      previousSeriesIds.current = null
    }
  }, [deferMs, retryCount])

  useEffect(() => {
    render()
  }, [option, updateDuration])

  if (loadFailed) {
    return (
      <div
        role='alert'
        className={`flex w-full min-w-0 flex-col items-center justify-center gap-2 rounded-md border border-dashed border-border/70 bg-muted/20 p-4 text-center text-xs text-muted-foreground ${className}`}
      >
        <span>
          {t('featureAvailability.unavailable')}
        </span>
        <Button
          type='button'
          size='sm'
          variant='outline'
          onClick={() => {
            setLoadFailed(false)
            setRetryCount((count) => count + 1)
          }}
        >
          {t('common.retry', { defaultValue: '重试' })}
        </Button>
      </div>
    )
  }

  return (
    <div
      ref={container}
      role='img'
      aria-label={label}
      data-ready='false'
      className={`w-full min-w-0 opacity-0 transition-opacity duration-200 data-[ready=true]:opacity-100 motion-reduce:transition-none ${className}`}
    />
  )
}
