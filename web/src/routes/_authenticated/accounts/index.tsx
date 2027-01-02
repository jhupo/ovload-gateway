import { z } from 'zod'
import { createFileRoute } from '@tanstack/react-router'
import { accountPlatform, isAccountPlatform } from '@/lib/upstream-platforms'
import { Accounts } from '@/features/accounts'

export const Route = createFileRoute('/_authenticated/accounts/')({
  validateSearch: z.object({
    query: z.string().max(200).transform((v) => v || undefined).optional().catch(undefined),
    provider: z
      .string()
      .transform((value) => {
        if (!value) return undefined
        const platform = accountPlatform(value)
        return isAccountPlatform(platform) ? platform : undefined
      })
      .optional()
      .catch(undefined),
    qualityStates: z.array(z.enum(['normal', 'suspected', 'degraded'])).optional().catch(undefined),
    status: z
      .enum([
        'normal',
        'quota_exhausted',
        'rate_limited',
        'disabled',
        'error',
      ])
      .optional()
      .catch(undefined),
    group: z.string().max(80)
      .transform((v) => v && v !== 'all' ? v : undefined)
      .optional().catch(undefined),
  }),
  component: Accounts,
})
