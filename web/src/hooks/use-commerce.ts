import { useRef } from 'react'
import { useQuery, type QueryKey } from '@tanstack/react-query'
import { commercePageKey, commercePlansKey, readCommercePlans } from '@/api/commerce'
import type { CommerceCommand, CommerceScope, Plan } from '@/api/contracts/commerce'
import { useIdentitySession } from '@/stores/identity-session'
import { useEngagementCommand } from './use-engagement'

const subscriptionPages = ['plans', 'subscriptions', 'subscribers', 'records'] as const
const commercePagesByAction = {
  save_plan: subscriptionPages,
  delete_plan: subscriptionPages,
  assign: subscriptionPages,
  adjust: subscriptionPages,
  reset_quota: subscriptionPages,
  revoke: subscriptionPages,
  redeem: ['redemptions', 'records'],
  generate: ['codes'],
  update_code: ['codes'],
  delete_code: ['codes', 'code-history'],
} satisfies Record<CommerceCommand['action'], readonly CommerceScope[]>

type CommerceEnvelope = { op: 'commerce'; key: string; command: CommerceCommand }

export function planDocument(plan: Plan) {
  const {
    id: _id,
    revision: _revision,
    subscriberCount: _subscribers,
    ...document
  } = plan
  return document
}

export function useCommercePlans() {
  const session = useIdentitySession((state) => state.session)
  const audience = session?.audience ?? 'customer'
  return useQuery({
    queryKey: commercePlansKey(audience, session?.id),
    queryFn: ({ signal }) => readCommercePlans(audience, signal),
    enabled: !!session,
    staleTime: 30_000,
    retry: false,
  })
}

export function useCommerceCommand(toastMutationError = true) {
  const owner = useIdentitySession((state) => state.session?.id)
  const pendingKeys = useRef(new Map<string, string>())
  const command = useEngagementCommand<CommerceEnvelope>((session, { command }) => {
    const keys: QueryKey[] = commercePagesByAction[command.action].map((scope) =>
      commercePageKey(session.audience, session.id, scope)
    )
    if (command.action === 'save_plan' || command.action === 'delete_plan')
      keys.push(commercePlansKey(session.audience, session.id))
    if (command.action === 'redeem')
      keys.push(['customer-wallet', session.id])
    return keys
  }, toastMutationError)
  return {
    busy: command.busy,
    execute: async (body: CommerceCommand) => {
      const signature = JSON.stringify([owner, body])
      const key = pendingKeys.current.get(signature) ?? crypto.randomUUID()
      pendingKeys.current.set(signature, key)
      await command.execute({ op: 'commerce', key, command: body })
      if (pendingKeys.current.get(signature) === key)
        pendingKeys.current.delete(signature)
    },
  }
}
