import { createFileRoute } from '@tanstack/react-router'
import { z } from 'zod'
import { GeneralSettings, type SettingsTab } from '@/features/general-settings'

export const Route = createFileRoute('/_authenticated/general-settings')({
  validateSearch: (search: Record<string, unknown>): { tab?: SettingsTab; publication?: string } => ({
    tab: search.tab === 'basic' || search.tab === 'login' || search.tab === 'legal' ? search.tab : undefined,
    publication: z.uuid().optional().catch(undefined).parse(search.publication),
  }),
  component: GeneralSettingsRoute,
})

function GeneralSettingsRoute() {
  const { tab, publication } = Route.useSearch()
  const navigate = Route.useNavigate()
  return (
    <GeneralSettings
      tab={tab ?? 'basic'}
      publication={publication}
      onTabChange={(next) => void navigate({ search: { tab: next } })}
      onPublication={(id) => void navigate({ search: { tab: 'legal', publication: id }, replace: true })}
    />
  )
}
