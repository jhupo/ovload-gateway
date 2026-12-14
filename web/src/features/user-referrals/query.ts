import { useMutation, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { referralKeys, transferReferral } from '@/api/referrals'
import { useIdentitySession } from '@/stores/identity-session'

export function useReferralSessionId() {
  return useIdentitySession(({ session }) => session?.audience === 'customer' ? session.id : undefined)
}

export function useReferralTransfer(sessionId: string | undefined) {
  const client = useQueryClient()
  return useMutation({
    mutationFn: async (key: string) => {
      if (!sessionId || useIdentitySession.getState().session?.id !== sessionId) {
        throw new Error('Session changed')
      }
      return transferReferral(key)
    },
    onSuccess: async () => {
      if (useIdentitySession.getState().session?.id !== sessionId) return
      await Promise.all([
        client.invalidateQueries({ queryKey: referralKeys.summary(sessionId) }),
        client.invalidateQueries({ queryKey: referralKeys.history(sessionId, 'transfers') }),
        client.invalidateQueries({ queryKey: ['customer-wallet', sessionId] }),
      ])
    },
    onError: (error) => {
      if (useIdentitySession.getState().session?.id === sessionId) toast.error(error.message)
    },
  })
}
