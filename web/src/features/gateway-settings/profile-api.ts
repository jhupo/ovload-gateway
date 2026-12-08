import { z } from 'zod'
import { platformRequest } from '@/api/platform-client'
import type { AccountPlatform } from '@/lib/upstream-platforms'

const headerMap = z.record(z.string(), z.string())
const effectiveProfile = z
  .object({
    originator: z.string().optional(),
    clientIdentifier: z.string().optional(),
    codexVersion: z.string().optional(),
    cliVersion: z.string().optional(),
    clientVersion: z.string().optional(),
    latestVersion: z.string().nullish(),
    checkedAtDisplay: z.string().nullish(),
    versionSource: z.enum(['official', 'bundled']),
    userAgent: z.string(),
    error: z.string().nullish(),
    headers: headerMap.optional(),
    httpSseHeaders: headerMap.optional(),
    websocketHeaders: headerMap.optional(),
  })
  .transform((profile) => ({
    ...profile,
    clientIdentifier: profile.originator ?? profile.clientIdentifier,
    version: profile.codexVersion ?? profile.cliVersion ?? profile.clientVersion,
  }))

const responseSchema = z.object({ effectiveProfile })

export async function fetchEffectiveProfile(
  provider: AccountPlatform,
  signal?: AbortSignal
) {
  const response = await platformRequest<unknown>(
    `/settings/client-profiles/${provider}`,
    { signal }
  )
  return responseSchema.parse(response).effectiveProfile
}
