import { createFileRoute } from '@tanstack/react-router'
import { redirectSignedIn, validateReturnLocation } from '@/lib/sign-in-session'
import { PendingSignIn, SignIn } from '@/features/auth/sign-in'

export const Route = createFileRoute('/(auth)/sign-in')({
  validateSearch: (search: Record<string, unknown>): { returnTo?: string; agreementChanged?: boolean } => ({
    returnTo: validateReturnLocation(search.returnTo),
    agreementChanged: search.agreementChanged === true || undefined,
  }),
  beforeLoad: ({ search }) => redirectSignedIn(search.returnTo),
  pendingMs: 200,
  pendingMinMs: 0,
  pendingComponent: PendingSignIn,
  component: SignIn,
})
