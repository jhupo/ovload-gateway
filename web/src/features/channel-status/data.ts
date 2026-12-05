import {
  workspaceSettingsApi,
  type ChannelStatusBucketDto,
  type ChannelStatusGroupDto,
  type ChannelStatusSnapshot,
  type ChannelStatusWindow,
} from '@/api/workspace-settings'
import type { Audience } from '@/api/types'
import { aggregatePlatformCounts } from '@/lib/upstream-platforms'

export const statusWindows = ['90m', '24h', '7d', '30d'] as const
export type StatusWindow = ChannelStatusWindow

export type StatusGroup = Omit<ChannelStatusGroupDto, 'providerCounts'> & {
  providers: string[]
}

export type StatusBucket = ChannelStatusBucketDto

export type StatusSnapshot = Omit<ChannelStatusSnapshot, 'groups'> & {
  groups: StatusGroup[]
}

export async function loadChannelStatus(
  audience: Audience,
  window: StatusWindow,
  signal: AbortSignal
): Promise<StatusSnapshot> {
  const snapshot = await workspaceSettingsApi.channelStatus(
    audience,
    window,
    signal
  )
  return {
    ...snapshot,
    groups: snapshot.groups.map(({ providerCounts, ...group }) => ({
      ...group,
      providers: Object.entries(aggregatePlatformCounts(providerCounts))
        .filter(([, count]) => count > 0)
        .map(([provider]) => provider),
    })),
  }
}

export function groupStatusSections(groups: StatusGroup[]) {
  const sections = new Map<string, StatusGroup[]>()
  for (const group of groups) {
    const provider =
      group.providers.length === 1
        ? group.providers[0]
        : group.providers.length > 1
          ? 'mixed'
          : 'unassigned'
    const rows = sections.get(provider) ?? []
    rows.push(group)
    sections.set(provider, rows)
  }
  return [...sections].map(([provider, rows]) => ({ provider, rows }))
}
