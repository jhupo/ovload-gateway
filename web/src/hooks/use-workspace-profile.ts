import { useQuery } from '@tanstack/react-query'
import {
  getProfileAvatar,
  profileAvatarImageUrl,
  type ProfileAvatarMetadata,
} from '@/api/profile-avatar'
import { useIdentitySession } from '@/stores/identity-session'

export function profileAvatarQueryKey(
  audience: string | null | undefined,
  ownerId: string | null | undefined
) {
  return ['profile-avatar', audience ?? 'none', ownerId ?? 'none'] as const
}

export function useWorkspaceProfile() {
  const session = useIdentitySession((state) => state.session)
  const saved = useIdentitySession((state) => state.profile)
  const audience = session?.audience
  const ownerId =
    session?.audience === 'management' ? session.principal_id : session?.user_id

  const avatarQuery = useQuery<ProfileAvatarMetadata>({
    queryKey: profileAvatarQueryKey(audience, ownerId),
    queryFn: ({ signal }) => getProfileAvatar(audience!, signal),
    enabled: Boolean(audience && ownerId),
    staleTime: 60_000,
    retry: false,
  })

  return {
    profile: {
      username: saved
        ? 'display_name' in saved
          ? saved.display_name
          : saved.username
        : '',
      email: saved && 'email' in saved ? saved.email : '',
      avatar: profileAvatarImageUrl(avatarQuery.data),
      registeredAt: saved?.created_at ?? null,
      concurrencyLimit:
        saved && 'max_concurrency' in saved ? saved.max_concurrency : null,
    },
    avatarMeta: avatarQuery.data ?? null,
    avatarQueryKey: profileAvatarQueryKey(audience, ownerId),
    audience: audience ?? null,
    isAvatarLoading: avatarQuery.isLoading,
  }
}
