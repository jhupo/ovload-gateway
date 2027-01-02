import { RequestErrorToast } from '@/components/request-error-toast'
import { useEffect, useEffectEvent, useRef, useState } from 'react'
import type { EChartsCoreOption, EChartsType } from 'echarts/core'
import { useTranslation } from 'react-i18next'

export type ChartPalette = {
  colors: string[]
  text: string
  grid: string
  surface: string
}

export function telemetryLine(
  id: string,
  name: string,
  data: Array<number | null>,
  color: string,
  { area = false, dashed = false, yAxisIndex = 0 }: {
    area?: boolean
    dashed?: boolean
    yAxisIndex?: number
  } = {}
) {
  const showAllPoints = data.length <= 31
  const isIsolated = (value: number | null, index: number) =>
    value !== null && data[index - 1] == null && data[index + 1] == null
  return {
    id,
    name,
    data,
    type: 'line' as const,
    yAxisIndex,
    smooth: 0.3,
    connectNulls: false,
    showSymbol: showAllPoints || data.some(isIsolated),
    showAllSymbol: true,
    symbol: showAllPoints
      ? 'circle'
      : (_: unknown, { dataIndex }: { dataIndex: number }) =>
          isIsolated(data[dataIndex], dataIndex) ? 'circle' : 'none',
    symbolSize: 4,
    itemStyle: { color },
    lineStyle: { color, width: 2, type: dashed ? 'dashed' as const : 'solid' as const },
    areaStyle: area ? { color, opacity: 0.1 } : undefined,
  }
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

export function TelemetryChart({
  option,
  label,
  className = 'h-64',
  deferMs = 0,
  tooltipKey,
  animateUpdates = true,
}: {
  option: (palette: ChartPalette) => EChartsCoreOption
  label: string
  className?: string
  deferMs?: number
  tooltipKey?: string
  animateUpdates?: boolean
}) {
  const { t, i18n } = useTranslation()
  const container = useRef<HTMLDivElement>(null)
  const instance = useRef<EChartsType | null>(null)
  const paletteRef = useRef<ChartPalette | null>(null)
  const previousSeriesIds = useRef<string[] | null>(null)
  const hasRendered = useRef(false)
  const hasPopulated = useRef(false)
  const lastSignature = useRef<string | null>(null)
  const [loadFailed, setLoadFailed] = useState(false)
  const [retryCount, setRetryCount] = useState(0)

  const readPalette = (): ChartPalette => {
    const styles = getComputedStyle(document.documentElement)
    const token = (name: string) =>
      styles.getPropertyValue(`--telemetry-${name}`).trim()
    return {
      colors: ['1', '2', '3', '4', '5', '6', '7'].map(token),
      text: token('text'),
      grid: token('grid'),
      surface: token('surface'),
    }
  }

  const render = useEffectEvent((animate = true, force = false) => {
    const chart = instance.current
    if (!chart) return

    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches
    const palette = paletteRef.current ?? (paletteRef.current = readPalette())
    const configuration = option(palette)
    const signature = JSON.stringify([configuration, label, i18n.language, tooltipKey])
    if (!force && signature === lastSignature.current) return

    const populated = hasMeaningfulData(configuration.series)
    const playInitialDraw =
      !hasRendered.current || (!hasPopulated.current && populated)
    const shouldAnimate =
      animate && !reduced && (playInitialDraw || animateUpdates)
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
        animationDurationUpdate: shouldAnimate ? 850 : 0,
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
    const refreshWithoutMotion = () => {
      paletteRef.current = null
      render(false, true)
    }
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
      paletteRef.current = null
      hasRendered.current = false
      hasPopulated.current = false
      lastSignature.current = null
      previousSeriesIds.current = null
    }
  }, [deferMs, retryCount])

  useEffect(() => {
    render()
  }, [option, label, i18n.language, tooltipKey])

  if (loadFailed) {
    return (
      <div className={className}>
        <RequestErrorToast
          message={t('featureAvailability.unavailable')}
          retry={() => {
            setLoadFailed(false)
            setRetryCount((count) => count + 1)
          }}
        />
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
