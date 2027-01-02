import { useMutation, useQuery, useQueryClient, type QueryKey } from '@tanstack/react-query'
import { toast } from 'sonner'
import { apiRequest } from '@/api/client'
import { useIdentitySession } from '@/stores/identity-session'
import type { IdentitySession } from '@/api/types'
import type {
  LotteryRound,
  LotteryWinner,
} from '@/api/contracts/engagement'
import { useErrorToast } from './use-error-toast'

export type LotteryState = {
  current: {
    id: number
    rewardCents: number
    winnerCount: number
    participantTarget: number
    minimumRechargeCents: number
    humanVerification: boolean
    participants: number
    joined: boolean
  } | null
  winners: (LotteryWinner & {
    round: number
    username: string
    email: string
    drawnAt: string
  })[]
  personalWinnings: Pick<LotteryRound, 'id' | 'rewardCents' | 'drawnAt'>[]
  rounds: LotteryRound[]
}
export function useEngagementQuery<T>(
  view: string,
  enabled = true,
  interval: number | false = 15000,
  staleTime = 0
) {
  const session = useIdentitySession((state) => state.session)
  const audience = session?.audience ?? 'customer'
  const query = useQuery({
    queryKey: ['engagement', audience, session?.id, view],
    queryFn: async ({ signal }) =>
      (
        await apiRequest<T>(
          audience,
          `/engagement/${encodeURIComponent(view)}`,
          { signal }
        )
      ).data,
    enabled: !!session && enabled,
    refetchInterval: interval,
    staleTime,
    retry: false,
  })
  useErrorToast(enabled ? query.error?.message : undefined, `engagement-${view}`, {
    retry: query.refetch,
    busy: query.isFetching,
  })
  return query
}

export function useEngagementCommand<T extends Record<string, unknown>>(
  invalidationKeys: (session: IdentitySession, body: T) => readonly QueryKey[],
  toastMutationError = true
) {
  const session = useIdentitySession((state) => state.session)
  const client = useQueryClient()
  const mutation = useMutation({
    mutationFn: async (body: T) => {
      if (!session || useIdentitySession.getState().session?.id !== session.id)
        throw new Error('Session changed')
      return (
        await apiRequest<unknown>(session.audience, '/engagement', {
          method: 'POST',
          body,
        })
      ).data
    },
    onSuccess: async (_, body) => {
      if (!session || useIdentitySession.getState().session?.id !== session.id) return
      await Promise.all(invalidationKeys(session, body).map((queryKey) => client.invalidateQueries({ queryKey })))
    },
    onError: toastMutationError ? (error) => {
      if (useIdentitySession.getState().session?.id === session?.id)
        toast.error(error.message)
    } : undefined,
  })
  return { execute: mutation.mutateAsync, busy: mutation.isPending }
}

export function useEngagement<T>(
  view: string,
  enabled = true,
  interval: number | false = 15000
) {
  const query = useEngagementQuery<T>(view, enabled, interval)
  const command = useEngagementCommand((session, body) => {
    if (body.op === 'lottery_challenge') return []
    const keys: QueryKey[] = [['engagement', session.audience, session.id, view]]
    if (session.audience === 'customer' && body.op === 'join_lottery')
      keys.push(['customer-wallet', session.id])
    return keys
  })
  return {
    data: query.data,
    isPending: query.isPending,
    isError: query.isError,
    error: query.error,
    isFetching: query.isFetching,
    refresh: query.refetch,
    ...command,
  }
}
