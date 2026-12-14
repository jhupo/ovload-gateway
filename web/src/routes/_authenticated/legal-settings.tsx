import { createFileRoute } from '@tanstack/react-router'
import { z } from 'zod'
import { LegalSettings } from '@/features/legal-settings'

export const Route = createFileRoute('/_authenticated/legal-settings')({
  validateSearch: (search: Record<string, unknown>): { publication?: string } => ({
    publication: z.uuid().optional().catch(undefined).parse(search.publication),
  }),
  component: LegalSettingsRoute,
})

function LegalSettingsRoute() {
  const { publication } = Route.useSearch()
  const navigate = Route.useNavigate()
  return (
    <LegalSettings
      publication={publication}
      onPublication={(id) => void navigate({ search: { publication: id }, replace: true })}
    />
  )
}
