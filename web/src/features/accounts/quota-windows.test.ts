import { describe, expect, it } from 'vitest'
import {
  orderedQuotaWindows,
  quotaPoolGroups,
  quotaWindowPercent,
  type AccountQuotaWindow,
} from './quota-windows'

function window(
  key: string,
  windowSeconds: number | null,
  limitId: string | null = null,
  usedPercent: number | null = 31
): AccountQuotaWindow {
  return {
    key,
    group: 'shortTerm',
    limitId,
    windowSeconds,
    labelDisplay: key,
    usedPercent,
    resetAtDisplay: '2026-11-21 22:39:39',
  }
}

describe('account quota windows', () => {
  it('shows the real five-hour window before the weekly window when both share the same group', () => {
    const weekly = window('weekly', 604_800)
    const fiveHours = window('five-hours', 18_000)
    const input = [weekly, fiveHours]
    expect(orderedQuotaWindows(input)).toEqual([fiveHours, weekly])
    expect(input).toEqual([weekly, fiveHours])
  })

  it('groups OpenAI quota windows into 5H and 7D slots', () => {
    const windows = [
      window('weekly', 604_800, 'codex', 40),
      window('five-hours', 18_000, 'codex', 12),
    ]
    const groups = quotaPoolGroups('openai', windows)
    expect(groups).toHaveLength(1)
    expect(groups[0]?.slots.map((s) => s.duration)).toEqual(['5H', '7D'])
    expect(groups[0]?.slots[0]?.window?.usedPercent).toBe(12)
    expect(groups[0]?.slots[1]?.window?.usedPercent).toBe(40)
  })

  it('groups Gemini per-model windows into Gemini and Claude / GPT pools without listing individual models', () => {
    const windows = [
      window('claude-opus-5-5', 18_000, null, 0),
      window('claude-sonnet-5-5', 18_000, null, 0),
      window('gpt-oss-120b', 18_000, null, 5),
      window('gemini-2.5-flash', 18_000, null, 34.2),
      window('gemini-3-flash', 18_000, null, 34.2),
      window('tab_flash_lite_preview', null, null, 0),
    ]
    const groups = quotaPoolGroups('gemini', windows)
    expect(groups.map((g) => g.id)).toEqual(['gemini', 'claude_gpt'])
    expect(groups[0]?.slots.map((s) => s.duration)).toEqual(['5H', '7D'])
    expect(groups[0]?.slots[0]?.window?.usedPercent).toBe(34.2)
    expect(groups[0]?.slots[1]?.window).toBeNull()
    expect(groups[1]?.slots[0]?.window?.usedPercent).toBe(5)
  })

  it('keeps an unavailable percentage unknown and clamps the rendered progress range', () => {
    expect(quotaWindowPercent(null)).toBeNull()
    expect(quotaWindowPercent(Number.NaN)).toBeNull()
    expect(quotaWindowPercent(Number.POSITIVE_INFINITY)).toBeNull()
    expect(quotaWindowPercent(100)).toBe(100)
    expect(quotaWindowPercent(31)).toBe(31)
    expect(quotaWindowPercent(-1)).toBe(0)
    expect(quotaWindowPercent(110)).toBe(100)
  })

  it('uses each reported Gemini quota group and its actual duration', () => {
    const sample = {
      ...window('summary/neon-1h/1h', 3600, 'neon', 18),
      windowLabelDisplay: 'Neon',
    }
    const result = quotaPoolGroups('gemini', [
      sample,
      { ...window('summary/3p-weekly/weekly', 604800, '3p'), windowLabelDisplay: 'Partner' },
    ])
    expect(result.map(({ label, slots }) => [label, slots.map((s) => s.duration)])).toEqual([
      ['Neon', ['1H']],
      ['Partner', ['7D']],
    ])
  })
})
