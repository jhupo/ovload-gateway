import { createFileRoute, redirect } from '@tanstack/react-router'

export const Route = createFileRoute('/_authenticated/user/referrals/')({
  beforeLoad: () => {
    throw redirect({ to: '/user/referrals/invitations', replace: true })
  },
})
