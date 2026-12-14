import { z } from 'zod'

export const requestLocationSchema = z.object({
  country: z.string(),
  region: z.string(),
  city: z.string(),
  timezone: z.string(),
})

const privacyStepSchema = z.object({
  scope: z.enum([
    'turn_metadata',
    'desktop_git_context',
    'environment_text',
    'request_body',
    'request_header',
  ]),
  selector: z.string(),
  action: z.enum(['regex_replace', 'set_value', 'rename_key', 'remove_field']),
  pattern: z.string().nullable(),
  replacement: z.string(),
  value: z.json(),
  replaceAll: z.boolean(),
  caseInsensitive: z.boolean(),
  multiLine: z.boolean(),
})
const privacyRuleSchema = z.object({
  id: z.string(),
  name: z.string(),
  enabled: z.boolean(),
  steps: z.array(privacyStepSchema),
})
export const privacyPolicySchema = z.object({
  enabled: z.boolean(),
  onError: z.enum(['skip_rule', 'reject_request']),
  rules: z.array(privacyRuleSchema),
})
