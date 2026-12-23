import { createFileRoute } from '@tanstack/react-router'
import { GeneralSettings, type SettingsTab } from '@/features/general-settings'

export const Route = createFileRoute('/_authenticated/general-settings')({
  validateSearch: (search: Record<string, unknown>): { tab?: SettingsTab } => ({
    tab: search.tab === 'login' || search.tab === 'legal' ? search.tab : undefined,
  }),
  component: GeneralSettingsRoute,
})

function GeneralSettingsRoute() {
  const { tab } = Route.useSearch()
  const navigate = Route.useNavigate()
  return (
    <GeneralSettings
      tab={tab ?? 'basic'}
      onTabChange={(next) => void navigate({ search: next === 'basic' ? {} : { tab: next } })}
    />
  )
}
