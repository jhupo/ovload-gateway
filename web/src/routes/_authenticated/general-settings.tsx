import { createFileRoute } from '@tanstack/react-router'
import { GeneralSettings } from '@/features/general-settings'

export const Route = createFileRoute('/_authenticated/general-settings')({
  validateSearch: (search: Record<string, unknown>): { tab?: string } => ({
    tab: search.tab === 'login' ? 'login' : undefined,
  }),
  component: GeneralSettingsRoute,
})

function GeneralSettingsRoute() {
  const { tab } = Route.useSearch()
  return <GeneralSettings initialTab={tab} />
}
