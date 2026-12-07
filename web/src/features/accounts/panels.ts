import type { UpstreamAccount } from '@/api/upstream-accounts'

export type AccountPanel = 'usage' | 'profile' | 'reset' | 'models'
export function accountPanels(account: UpstreamAccount): AccountPanel[] {
  const oauth = account.authenticationKind === 'oauth'
  return [
    'usage',
    ...(account.provider === 'gemini' && account.authenticationKind === 'api_key'
      ? ['models' as const]
      : []),
    ...(oauth &&
    (account.capabilities.profile || account.capabilities.subscription)
      ? ['profile' as const]
      : []),
    ...(oauth && account.capabilities.resetCredits ? ['reset' as const] : []),
  ]
}
