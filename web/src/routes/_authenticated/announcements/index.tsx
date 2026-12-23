import { z } from 'zod'
import { createFileRoute } from '@tanstack/react-router'
import { Announcements } from '@/features/announcements'

export const Route = createFileRoute('/_authenticated/announcements/')({
  validateSearch: z.object({
    query: z.string().max(200).transform((v) => v || undefined).optional().catch(undefined),
    status: z
      .enum(['draft', 'published', 'scheduled', 'archived'])
      .optional()
      .catch(undefined),
    delivery: z.enum(['silent', 'popup']).optional().catch(undefined),
  }),
  component: Announcements,
})
