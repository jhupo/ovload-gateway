import { expect, test } from 'vitest'
import { auditErrors, contentPolicySchema, defaultAuditDraft, endpointSchema } from './audit-draft'

test('default audit settings validate and allow requests on failure', () => {
  expect(auditErrors(defaultAuditDraft)).toEqual({})
  expect(defaultAuditDraft.prompt.failureAction).toBe('allow')
  expect(defaultAuditDraft.content.failureAction).toBe('allow')
})

test('release-before-audit rejects blocking or fail-closed policies', () => {
  const policy = { ...defaultAuditDraft.content, delivery: 'observe' }
  expect(contentPolicySchema.safeParse(policy).success).toBe(true)
  expect(contentPolicySchema.safeParse({ ...policy, mode: 'block' }).success).toBe(false)
  expect(auditErrors({
    ...defaultAuditDraft,
    content: { ...defaultAuditDraft.content, delivery: 'observe', failureAction: 'block' },
  })).toEqual({ 'content.delivery': 'streamPolicyError' })
})

test.each([
  ['jev-latest', true], ['jev-preview', true], ['jev-1.2.3', true],
  ['jev-00.01.02', true], ['jev-1.2', false], ['jev-1.2.3.4', false],
  ['jev-1.2.3-rc.1', false], ['jev-1.2.3+build', false],
] as const)('validates model version %s', (model, valid) => {
  expect(endpointSchema.shape.model.safeParse(model).success).toBe(valid)
})
