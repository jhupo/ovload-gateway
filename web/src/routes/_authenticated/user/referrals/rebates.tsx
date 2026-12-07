import { createFileRoute } from '@tanstack/react-router'
import { UserReferrals } from '@/features/user-referrals'

export const Route = createFileRoute('/_authenticated/user/referrals/rebates')({
  component: () => <UserReferrals kind='rebates' />,
})
