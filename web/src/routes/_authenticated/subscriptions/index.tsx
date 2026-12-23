import { z } from 'zod'
import { createFileRoute } from '@tanstack/react-router'
import { Subscriptions } from '@/features/subscriptions'

export const Route = createFileRoute('/_authenticated/subscriptions/')({
  validateSearch: z.object({
    query: z.string().max(200).transform((v) => v || undefined).optional().catch(undefined),
    status: z
      .enum([
        'active',
        'scheduled',
        'expired',
        'revoked',
        'published',
        'unpublished',
      ])
      .optional()
      .catch(undefined),
    plan: z.string().max(100)
      .transform((v) => v && v !== 'all' ? v : undefined)
      .optional().catch(undefined),
  }),
  component: Subscriptions,
})
