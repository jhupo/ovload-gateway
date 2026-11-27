import { apiRequest } from './client'
import type { Audience } from './types'

export type ProfileAvatarMetadata = {
  revision: number
  has_avatar: boolean
  url: string | null
  width: number | null
  height: number | null
  updated_at: string | null
}

export const ALLOWED_AVATAR_MIME_TYPES = [
  'image/png',
  'image/jpeg',
  'image/webp',
] as const

export const MAX_AVATAR_UPLOAD_BYTES = 2 * 1024 * 1024

export function profileAvatarImageUrl(
  meta: ProfileAvatarMetadata | undefined
): string | null {
  if (!meta?.has_avatar || !meta.url) return null
  return `${meta.url}?v=${meta.revision}`
}

export async function getProfileAvatar(
  audience: Audience,
  signal?: AbortSignal
): Promise<ProfileAvatarMetadata> {
  const { data } = await apiRequest<ProfileAvatarMetadata>(
    audience,
    '/profile/avatar',
    { signal }
  )
  return data
}

export async function uploadProfileAvatar(
  audience: Audience,
  file: File,
  revision: number
): Promise<ProfileAvatarMetadata> {
  const { data } = await apiRequest<ProfileAvatarMetadata>(
    audience,
    '/profile/avatar',
    {
      method: 'PUT',
      body: file,
      revision: `"${revision}"`,
    }
  )
  return data
}

export async function deleteProfileAvatar(
  audience: Audience,
  revision: number
): Promise<ProfileAvatarMetadata> {
  const { data } = await apiRequest<ProfileAvatarMetadata>(
    audience,
    '/profile/avatar',
    {
      method: 'DELETE',
      revision: `"${revision}"`,
    }
  )
  return data
}
