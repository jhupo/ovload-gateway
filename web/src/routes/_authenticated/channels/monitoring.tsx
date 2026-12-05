import { createFileRoute, redirect } from '@tanstack/react-router'

export const Route = createFileRoute('/_authenticated/channels/monitoring')({
  beforeLoad: () => {
    throw redirect({ to: '/page-settings' })
  },
})
