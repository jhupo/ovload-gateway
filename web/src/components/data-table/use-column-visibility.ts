import { useCallback, useState } from 'react'
import type { OnChangeFn, VisibilityState } from '@tanstack/react-table'

/** Only explicit choices override the defaults for the current table width. */
export function useColumnVisibility(initial: VisibilityState, collapseBelow?: Record<string, number>) {
  const [width, setWidth] = useState(Infinity)
  const [choices, setChoices] = useState<VisibilityState>({})
  const measure = useCallback((element: HTMLDivElement | null) => {
    if (!element) return
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width))
    observer.observe(element)
    return () => observer.disconnect()
  }, [])
  const defaults = { ...initial }
  for (const [id, minimum] of Object.entries(collapseBelow ?? {})) {
    defaults[id] = width >= minimum
  }
  const onChange: OnChangeFn<VisibilityState> = (change) => {
    setChoices((previous) => {
      const current = { ...defaults, ...previous }
      const next = typeof change === 'function' ? change(current) : change
      const result = { ...previous }
      for (const [id, visible] of Object.entries(next)) {
        if (visible !== current[id]) result[id] = visible
      }
      return result
    })
  }
  return {
    columnVisibility: { ...defaults, ...choices },
    onColumnVisibilityChange: onChange,
    frameRef: collapseBelow ? measure : undefined,
  }
}
