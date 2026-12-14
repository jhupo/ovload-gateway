import type { IdentitySession } from '@/api/types'
import { useIdentitySession } from '@/stores/identity-session'

export function seedIdentitySession(session: IdentitySession) {
  useIdentitySession.getState().clear()
  useIdentitySession.setState({ session })
}
