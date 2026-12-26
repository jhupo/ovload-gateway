import { useSettingsGroupsQuery } from '@/hooks/use-settings-options'

export function useAnnouncementGroups(enabled = true) {
  return useSettingsGroupsQuery(enabled)
}
