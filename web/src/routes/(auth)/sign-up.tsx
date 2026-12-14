import { createFileRoute } from '@tanstack/react-router'
import { SignUp } from '@/features/auth/sign-up'

export const Route = createFileRoute('/(auth)/sign-up')({
  validateSearch: (search: Record<string, unknown>): { agreementChanged?: boolean } => ({
    agreementChanged: search.agreementChanged === true || undefined,
  }),
  component: SignUp,
})
