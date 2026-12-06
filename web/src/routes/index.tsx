import { createFileRoute, redirect } from '@tanstack/react-router'
import { Loader2 } from 'lucide-react'
import { redirectSignedIn } from '@/lib/sign-in-session'

export const Route = createFileRoute('/')({
  beforeLoad: async () => {
    await redirectSignedIn()
    throw redirect({ to: '/sign-in', replace: true })
  },
  pendingComponent: () => (
    <main className='flex min-h-svh items-center justify-center bg-background text-muted-foreground'>
      <Loader2 className='size-5 animate-spin' aria-hidden='true' />
    </main>
  ),
})
