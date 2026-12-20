import {
  createEmailTemplates,
  readEmailTemplates,
  type EmailTemplates,
} from './templates'

export type MailDraft = {
  smtpHost: string
  smtpPort: string
  smtpUsername: string
  smtpUseTls: boolean
  senderEmail: string
  senderName: string
  templates: EmailTemplates
}

export const initialMailDraft: MailDraft = {
  smtpHost: '',
  smtpPort: '587',
  smtpUsername: '',
  smtpUseTls: true,
  senderEmail: '',
  senderName: '',
  templates: createEmailTemplates(),
}

function validHost(value: string) {
  if (!value || value.length > 253 || /[\s/@?#\\]/.test(value)) return false
  try {
    const url = new URL(`https://${value}`)
    return url.hostname === value.toLowerCase() && !url.port
  } catch {
    return false
  }
}

export function mailDraftErrors(draft: MailDraft) {
  const errors: Partial<Record<keyof MailDraft, string>> = {}
  if (
    ![
      draft.smtpHost,
      draft.smtpUsername,
      draft.senderEmail,
      draft.senderName,
    ].some((value) => value.trim()) &&
    draft.smtpPort === '587'
  )
    return errors
  if (!validHost(draft.smtpHost.trim())) errors.smtpHost = 'hostError'
  if (
    !/^\d+$/.test(draft.smtpPort.trim()) ||
    Number(draft.smtpPort) < 1 ||
    Number(draft.smtpPort) > 65535
  )
    errors.smtpPort = 'portError'
  if (draft.smtpUsername.trim().length > 254)
    errors.smtpUsername = 'usernameError'
  if (
    draft.senderEmail.trim().length > 254 ||
    !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(draft.senderEmail.trim())
  )
    errors.senderEmail = 'emailError'
  if (draft.senderName.trim().length > 100)
    errors.senderName = 'senderNameError'
  return errors
}

export function normalizeMailDraft(
  draft: MailDraft,
  saved?: Pick<MailDraft, 'smtpPort' | 'smtpUseTls'>
): MailDraft {
  const port = Number(draft.smtpPort)
  // Do not spread external state into the persisted draft: secrets are excluded.
  return {
    smtpHost: draft.smtpHost.trim().toLowerCase(),
    smtpPort: String(port),
    smtpUsername: draft.smtpUsername.trim(),
    smtpUseTls:
      saved && port === Number(saved.smtpPort) ? saved.smtpUseTls : port !== 25,
    senderEmail: draft.senderEmail.trim(),
    senderName: draft.senderName.trim(),
    templates: readEmailTemplates(draft.templates),
  }
}
