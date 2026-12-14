import { z } from 'zod'
import { apiRequest } from './client'
import { ApiError } from './errors'
import type { LegalLocale } from './legal'

export type AuthSettings = {
  enabled_providers: string[]
  revision: number
  registration_enabled: boolean
  verification_required: boolean
  recovery_enabled: boolean
  allowed_domains: string[]
  default_user_concurrency: number
  default_user_rpm: number
  default_customer_concurrency: number
  default_customer_rpm: number
  gift_usd: string
}
export type ConsentSubmission = { set_id: string; locale: LegalLocale }

const consentPolicy = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('disabled') }),
  z.object({ kind: z.literal('pending_publication') }),
  z.object({
    kind: z.literal('required'),
    set_id: z.uuid(),
    documents: z.array(z.object({
      slug: z.string().regex(/^[a-z0-9]+(?:-[a-z0-9]+)*$/),
      release_id: z.uuid(),
      titles: z.object({ zh: z.string().min(1), en: z.string().min(1) }),
    })).min(1),
  }),
])

const publicAuthSettings = z.object({
  revision: z.number().int().nonnegative(),
  registration_enabled: z.boolean(),
  verification_required: z.boolean(),
  recovery_enabled: z.boolean(),
  mail_available: z.boolean(),
  oauth_providers: z.array(z.string()),
  oauth_available: z.array(z.string()),
  consent: consentPolicy,
})

export type PublicAuthSettings = z.infer<typeof publicAuthSettings>
export const authSettingsApi = {
  load: async (signal?: AbortSignal) =>
    (await apiRequest<AuthSettings>('management', '/auth/settings', { signal }))
      .data,
  update: async (value: AuthSettings, signal?: AbortSignal) =>
    (
      await apiRequest<AuthSettings>('management', '/auth/settings', {
        method: 'PATCH',
        body: value,
        revision: value.revision,
        signal,
      })
    ).data,
  publicLoad: async (signal?: AbortSignal) => {
    const { data } = await apiRequest<unknown>(
      'customer',
      '/auth/registration-policy',
      { public: true, signal }
    )
    const parsed = publicAuthSettings.safeParse(data)
    if (!parsed.success)
      throw new ApiError(503, 'identity.unavailable', 'Invalid sign-in policy')
    return parsed.data
  },
}
