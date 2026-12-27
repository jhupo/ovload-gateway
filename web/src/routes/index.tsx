import { createFileRoute, redirect } from '@tanstack/react-router'
import { managementHomePath } from '@/lib/route-authority'
import { useIdentitySession } from '@/stores/identity-session'

export const Route = createFileRoute('/')({
  beforeLoad: () => {
    const session = useIdentitySession.getState().session
    if (session) {
      throw redirect({
        to: session.audience === 'customer' ? '/user/dashboard' : managementHomePath(),
        replace: true,
      })
    }
    throw redirect({ to: '/sign-in', replace: true })
  },
})
