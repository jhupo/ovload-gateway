import { expect, test } from 'vitest'
import { defaultAuditDraft, normalizeAuditDraft, type AuditDraft } from './audit-draft'

const partialSampling = {
  ...defaultAuditDraft,
  shared: { ...defaultAuditDraft.shared, sampleRate: '25' },
}

test.each(['prompt', 'content'] as const)(
  'normalizes sampling when switching %s to blocking mode',
  (stage) => {
    const edited: AuditDraft = {
      ...partialSampling,
      [stage]: { ...partialSampling[stage], mode: 'block' },
    }
    expect(normalizeAuditDraft(edited, partialSampling).shared.sampleRate).toBe(
      '100'
    )
    expect(normalizeAuditDraft(edited).shared.sampleRate).toBe('25')
  }
)

test('normalizes sampling before saving an enabled blocking stage', () => {
  const edited: AuditDraft = {
    ...partialSampling,
    content: { ...partialSampling.content, mode: 'block', enabled: true },
  }
  expect(normalizeAuditDraft(edited).shared.sampleRate).toBe('100')
})

test('keeps partial sampling in observe mode', () => {
  expect(normalizeAuditDraft(partialSampling)).toBe(partialSampling)
})
