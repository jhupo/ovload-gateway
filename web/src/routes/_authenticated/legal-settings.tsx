import { createFileRoute, Navigate } from '@tanstack/react-router'
import { z } from 'zod'

export const Route = createFileRoute('/_authenticated/legal-settings')({
  validateSearch: (search: Record<string, unknown>): { publication?: string } => ({
    publication: z.uuid().optional().catch(undefined).parse(search.publication),
  }),
  component: LegalSettingsRedirect,
})

function LegalSettingsRedirect() {
  const { publication } = Route.useSearch()
  return (
    <Navigate
      to='/general-settings'
      search={{ tab: 'legal', ...(publication ? { publication } : {}) }}
      replace
    />
  )
}
