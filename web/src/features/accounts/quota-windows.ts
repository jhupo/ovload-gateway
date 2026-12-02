import type { UpstreamAccount } from '@/api/upstream-accounts'

export type AccountQuotaWindow = UpstreamAccount['quota']['windows'][number]

export const FIVE_HOUR_WINDOW_SECONDS = 18_000
export const WEEKLY_WINDOW_SECONDS = 604_800

export type QuotaSlot = {
  duration: string
  window: AccountQuotaWindow | null
}

export type QuotaPoolGroup = {
  id: string
  label: string
  slots: QuotaSlot[]
}

// Keep each quota bucket together, with its shorter window before its weekly
// window. The duration comes from the provider; the UI never guesses a window.
export function orderedQuotaWindows(windows: readonly AccountQuotaWindow[]) {
  return [...windows].sort((left, right) => {
    const leftBucket = left.limitId ?? ''
    const rightBucket = right.limitId ?? ''
    if (leftBucket !== rightBucket)
      return leftBucket.localeCompare(rightBucket, 'en-US')
    const leftDuration = left.windowSeconds ?? Number.POSITIVE_INFINITY
    const rightDuration = right.windowSeconds ?? Number.POSITIVE_INFINITY
    if (leftDuration !== rightDuration) return leftDuration - rightDuration
    return 0
  })
}

export function quotaWindowPercent(value: number | null | undefined) {
  if (value == null || !Number.isFinite(value)) return null
  return Math.max(0, Math.min(100, value))
}

function classifyGeminiPool(
  window: AccountQuotaWindow
): { id: 'gemini' | 'claude_gpt'; label: string } | null {
  const id = (window.limitId ?? window.key).toLocaleLowerCase('en-US')
  if (id.startsWith('tab_')) return null
  if (id === 'gemini' || id.startsWith('gemini'))
    return { id: 'gemini', label: 'Gemini' }
  if (
    id === 'claude_gpt' ||
    id.startsWith('claude') ||
    id.startsWith('gpt')
  )
    return { id: 'claude_gpt', label: 'Claude / GPT' }
  return null
}

export function quotaDuration(seconds: number | null | undefined) {
  if (seconds == null || !Number.isInteger(seconds) || seconds <= 0) return ''
  if (seconds % 86_400 === 0) return `${seconds / 86_400}D`
  if (seconds % 3600 === 0) return `${seconds / 3600}H`
  if (seconds % 60 === 0) return `${seconds / 60}M`
  return `${seconds}S`
}

function mergeSlotWindow(
  current: AccountQuotaWindow | null,
  candidate: AccountQuotaWindow
): AccountQuotaWindow {
  if (!current) return candidate
  const currentPct = quotaWindowPercent(current.usedPercent)
  const nextPct = quotaWindowPercent(candidate.usedPercent)
  const usedPercent =
    currentPct == null
      ? nextPct
      : nextPct == null
        ? currentPct
        : Math.max(currentPct, nextPct)
  const resetAtDisplay =
    !current.resetAtDisplay
      ? candidate.resetAtDisplay
      : !candidate.resetAtDisplay
        ? current.resetAtDisplay
        : current.resetAtDisplay <= candidate.resetAtDisplay
          ? current.resetAtDisplay
          : candidate.resetAtDisplay
  return {
    ...current,
    usedPercent,
    resetAtDisplay,
    limitReached: current.limitReached || candidate.limitReached,
  }
}

export function quotaPoolGroups(
  provider: string,
  windows: readonly AccountQuotaWindow[]
): QuotaPoolGroup[] {
  if (!windows.length) return []

  if (provider.toLocaleLowerCase('en-US') === 'gemini') {
    const pools = new Map<string, QuotaPoolGroup>()
    for (const window of orderedQuotaWindows(windows)) {
      const summary = window.key.startsWith('summary/') && !!window.limitId
      const pool = summary
        ? {
            id: window.limitId!,
            label: window.windowLabelDisplay ?? window.labelDisplay,
          }
        : classifyGeminiPool(window)
      // Older snapshots may have per-model samples without a shared pool.
      if (!pool && window.key.startsWith('tab_')) continue
      const group = pool ?? {
        id: window.limitId ?? window.key,
        label: window.limitName ?? window.labelDisplay,
      }
      const entry: QuotaPoolGroup = pools.get(group.id) ?? { ...group, slots: [] }
      if (summary) entry.label = group.label
      const duration = quotaDuration(window.windowSeconds)
      const slot = entry.slots.find((item) => item.duration === duration)
      if (slot) slot.window = mergeSlotWindow(slot.window, window)
      else entry.slots.push({ duration, window })
      if (!summary && pool) {
        for (const expected of ['5H', '7D'] as const) {
          if (!entry.slots.some((item) => item.duration === expected))
            entry.slots.push({ duration: expected, window: null })
        }
      }
      pools.set(group.id, entry)
    }
    const seconds = (slot: QuotaSlot) => {
      if (slot.window) return slot.window.windowSeconds ?? Number.POSITIVE_INFINITY
      return slot.duration === '5H' ? FIVE_HOUR_WINDOW_SECONDS : WEEKLY_WINDOW_SECONDS
    }
    for (const pool of pools.values())
      pool.slots.sort((left, right) => seconds(left) - seconds(right))
    return [...pools.values()].sort((a, b) =>
      Number(b.id === 'gemini') - Number(a.id === 'gemini') ||
      a.label.localeCompare(b.label)
    )
  }

  const pools = new Map<string, QuotaPoolGroup>()
  for (const window of orderedQuotaWindows(windows)) {
    const id = window.limitId ?? 'primary'
    const pool: QuotaPoolGroup = pools.get(id) ?? {
      id,
      label: window.limitName ?? window.limitId ?? '',
      slots: [],
    }
    pool.slots.push({ duration: quotaDuration(window.windowSeconds), window })
    pools.set(id, pool)
  }
  return [...pools.values()]
}
