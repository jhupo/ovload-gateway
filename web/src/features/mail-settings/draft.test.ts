import { expect, test } from 'vitest'
import { initialMailDraft, normalizeMailDraft } from './draft'

test.each([
  ['025', false],
  ['465', true],
  ['587', true],
] as const)('derives SMTP TLS from port %s', (smtpPort, smtpUseTls) => {
  expect(
    normalizeMailDraft({ ...initialMailDraft, smtpPort, smtpUseTls: !smtpUseTls })
  ).toMatchObject({ smtpPort: String(Number(smtpPort)), smtpUseTls })
})

test('preserves port-25 STARTTLS when editing the sender name', () => {
  const saved = { ...initialMailDraft, smtpPort: '25', smtpUseTls: true }
  expect(
    normalizeMailDraft({ ...saved, senderName: 'New sender' }, saved)
  ).toMatchObject({ smtpPort: '25', smtpUseTls: true, senderName: 'New sender' })
})

test('preserves TLS when the port changes only in formatting', () => {
  const saved = { ...initialMailDraft, smtpPort: '25', smtpUseTls: true }
  expect(normalizeMailDraft({ ...saved, smtpPort: '025' }, saved)).toMatchObject({
    smtpPort: '25',
    smtpUseTls: true,
  })
})

test('derives TLS when switching to port 25', () => {
  const saved = initialMailDraft
  expect(normalizeMailDraft({ ...saved, smtpPort: '25' }, saved)).toMatchObject({
    smtpPort: '25',
    smtpUseTls: false,
  })
})
