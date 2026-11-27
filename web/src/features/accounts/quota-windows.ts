import type { UpstreamAccount } from '@/api/upstream-accounts'

export type AccountQuotaWindow = UpstreamAccount['quota']['windows'][number]

export const FIVE_HOUR_WINDOW_SECONDS = 18_000
export const WEEKLY_WINDOW_SECONDS = 604_800

export type QuotaSlot = {
  duration: '5H' | '7D'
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

function isWeeklyWindow(window: AccountQuotaWindow) {
  if (window.windowSeconds != null)
    return window.windowSeconds >= WEEKLY_WINDOW_SECONDS
  return window.key.toLocaleLowerCase('en-US').endsWith(':7d')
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

/**
 * 将账号配额窗口按业务池归一化为标准的 5H + 7D 结构：
 * - Gemini：拆分为「Gemini」与「Claude / GPT」两个共享池，不平铺单模型明细
 * - OpenAI / GPT 及其他平台：直接按 5H / 7D 主窗口展示
 */
export function quotaPoolGroups(
  provider: string,
  windows: readonly AccountQuotaWindow[]
): QuotaPoolGroup[] {
  if (!windows.length) return []

  if (provider.toLocaleLowerCase('en-US') === 'gemini') {
    const pools = new Map<
      'gemini' | 'claude_gpt',
      {
        label: string
        fiveHour: AccountQuotaWindow | null
        weekly: AccountQuotaWindow | null
      }
    >()
    for (const window of windows) {
      const pool = classifyGeminiPool(window)
      if (!pool) continue
      const entry = pools.get(pool.id) ?? {
        label: pool.label,
        fiveHour: null,
        weekly: null,
      }
      if (isWeeklyWindow(window)) {
        entry.weekly = mergeSlotWindow(entry.weekly, window)
      } else {
        entry.fiveHour = mergeSlotWindow(entry.fiveHour, window)
      }
      pools.set(pool.id, entry)
    }
    const orderedIds: ('gemini' | 'claude_gpt')[] = ['gemini', 'claude_gpt']
    return orderedIds
      .filter((id) => pools.has(id))
      .map((id) => {
        const entry = pools.get(id)!
        return {
          id,
          label: entry.label,
          slots: [
            { duration: '5H', window: entry.fiveHour },
            { duration: '7D', window: entry.weekly },
          ],
        }
      })
  }

  const ordered = orderedQuotaWindows(windows)
  const fiveHour =
    ordered.find((w) => w.windowSeconds === FIVE_HOUR_WINDOW_SECONDS) ?? null
  const weekly =
    ordered.find((w) => w.windowSeconds === WEEKLY_WINDOW_SECONDS) ?? null
  if (fiveHour || weekly) {
    return [
      {
        id: 'primary',
        label: 'GPT',
        slots: [
          { duration: '5H', window: fiveHour },
          { duration: '7D', window: weekly },
        ],
      },
    ]
  }
  const fallback =
    ordered.find((w) => w.role === 'primary') ?? ordered[0] ?? null
  return fallback
    ? [
        {
          id: fallback.limitId ?? 'primary',
          label: fallback.limitName ?? fallback.labelDisplay,
          slots: [{ duration: '5H', window: fallback }],
        },
      ]
    : []
}
