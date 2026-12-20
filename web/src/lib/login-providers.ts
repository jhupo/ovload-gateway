export const loginProviders = ['github', 'google', 'linuxdo'] as const
export type LoginProvider = (typeof loginProviders)[number]
export type QuickLoginConfig = {
  identityBindingEnabled: boolean
  providers: Record<LoginProvider, { clientId: string; callbackUrl: string }>
}

export function oauthCallbackUrl(provider: LoginProvider, saved: string) {
  if (saved.trim()) return saved
  const url = new URL(
    `/api/v1/auth/oauth/${provider}/callback`,
    window.location.origin
  )
  // The security policy only accepts HTTPS callback URLs.
  url.protocol = 'https:'
  return url.href
}
