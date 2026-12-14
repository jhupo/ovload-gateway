import { createFileRoute } from '@tanstack/react-router'
import { z } from 'zod'
import { referralHistoryKind } from '@/api/contracts/engagement'
import { UserReferrals } from '@/features/user-referrals'

export const Route = createFileRoute('/_authenticated/user/referrals')({
  validateSearch: z.object({
    tab: referralHistoryKind.optional().catch(undefined),
  }),
  component: UserReferrals,
})
