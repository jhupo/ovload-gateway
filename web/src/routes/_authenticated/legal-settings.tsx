import { createFileRoute, redirect } from '@tanstack/react-router'
import { z } from 'zod'

export const Route = createFileRoute('/_authenticated/legal-settings')({
  validateSearch: (search: Record<string, unknown>): { publication?: string } => ({
    publication: z.uuid().optional().catch(undefined).parse(search.publication),
  }),
  beforeLoad: ({ search }) => {
    throw redirect({
      to: '/general-settings',
      search: { tab: 'legal', publication: search.publication },
      replace: true,
    })
  },
})
