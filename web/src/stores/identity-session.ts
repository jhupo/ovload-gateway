import { create } from 'zustand'
import { apiRequest } from '@/api/client'
import { ApiError } from '@/api/errors'
import { installSessionPort } from '@/api/session-port'
import type {
  Audience,
  CustomerProfile,
  IdentitySession,
  ManagementProfile,
  PermissionGrant,
} from '@/api/types'

type IdentityState = {
  session: IdentitySession | null
  profile: CustomerProfile | ManagementProfile | null
  grants: PermissionGrant[]
  sessionExpired: boolean
  setProfile: (profile: CustomerProfile | ManagementProfile) => void
  clear: () => void
  invalidateSession: (expectedId: string | undefined) => boolean
  restore: (audience: Audience) => Promise<IdentitySession>
  initialize: (
    request: () => Promise<IdentitySession>,
    beforeCommit: () => void
  ) => Promise<IdentitySession>
  refreshProfile: () => Promise<void>
  refreshPermissions: () => Promise<void>
}

let restoreInFlight:
  | { audience: Audience; promise: Promise<IdentitySession> }
  | undefined
let signInInFlight: { epoch: number; promise: Promise<IdentitySession> } | undefined
let identityEpoch = 0
const audienceHintKey = 'ovload.last-audience'

function rememberAudience(audience: Audience) {
  try {
    localStorage.setItem(audienceHintKey, audience)
  } catch {
    /* The HttpOnly cookie remains authoritative when browser storage is blocked. */
  }
}

async function loadSnapshot(session: IdentitySession, audience: Audience) {
  const [{ data: profile }, permissions] = await Promise.all([
    apiRequest<CustomerProfile | ManagementProfile>(audience, '/profile'),
    audience === 'management'
      ? apiRequest<{ items: PermissionGrant[] }>(audience, '/session/permissions')
      : undefined,
  ])
  const grants = permissions?.data.items ?? []
  const ownsProfile = audience === 'management'
    ? 'username' in profile && profile.id === session.principal_id
    : 'tenant_id' in profile &&
      profile.id === session.user_id &&
      profile.tenant_id === session.tenant_id
  if (
    session.audience !== audience ||
    !ownsProfile ||
    grants.some((grant) => grant.principal_id !== session.principal_id)
  ) {
    throw new ApiError(503, 'identity.unavailable', 'Invalid session owner')
  }
  return { session, profile, grants, sessionExpired: false }
}

function checkEpoch(fence: number) {
  if (identityEpoch !== fence)
    throw new ApiError(409, 'identity.session_changed', 'Session changed')
}

export const useIdentitySession = create<IdentityState>((set, get) => ({
  session: null,
  profile: null,
  grants: [],
  sessionExpired: false,
  setProfile: (profile) => set({ profile }),
  clear: () => {
    identityEpoch++
    restoreInFlight = undefined
    set({ session: null, profile: null, grants: [], sessionExpired: false })
  },
  invalidateSession: (expectedId) => {
    if (!expectedId || get().session?.id !== expectedId) return false
    identityEpoch++
    restoreInFlight = undefined
    set({ session: null, profile: null, grants: [], sessionExpired: true })
    return true
  },
  restore: (audience) => {
    const signIn = signInInFlight
    if (signIn?.epoch === identityEpoch) {
      return signIn.promise.then((session) => {
        checkEpoch(signIn.epoch)
        if (session.audience !== audience) {
          throw new ApiError(401, 'identity.unauthorized', 'No session for this audience')
        }
        return session
      })
    }
    if (restoreInFlight?.audience === audience) return restoreInFlight.promise
    const fence = ++identityEpoch
    const promise = apiRequest<IdentitySession>(audience, '/session')
      .then(async ({ data }) => {
        checkEpoch(fence)
        const snapshot = await loadSnapshot(data, audience)
        checkEpoch(fence)
        set(snapshot)
        rememberAudience(data.audience)
        return data
      })
      .finally(() => {
        if (restoreInFlight?.promise === promise) restoreInFlight = undefined
      })
    restoreInFlight = { audience, promise }
    return promise
  },
  initialize: (request, beforeCommit) => {
    const fence = ++identityEpoch
    restoreInFlight = undefined
    const promise = (async () => {
      const session = await request()
      checkEpoch(fence)
      const snapshot = await loadSnapshot(session, session.audience)
      checkEpoch(fence)
      beforeCommit()
      set(snapshot)
      rememberAudience(session.audience)
      return session
    })().finally(() => {
      if (signInInFlight?.epoch === fence) signInInFlight = undefined
    })
    signInInFlight = { epoch: fence, promise }
    return promise
  },
  refreshProfile: async () => {
    const session = get().session
    const fence = identityEpoch
    if (!session) return
    try {
      const { data } = await apiRequest<CustomerProfile | ManagementProfile>(
        session.audience,
        '/profile'
      )
      if (identityEpoch === fence && get().session?.id === session.id)
        set({ profile: data })
    } catch (error) {
      // A completed sign-in supersedes requests for the previous owner.
      if (identityEpoch !== fence && get().session && get().session?.id !== session.id) return
      throw error
    }
  },
  refreshPermissions: async () => {
    const session = get().session
    const fence = identityEpoch
    if (session?.audience !== 'management') return
    try {
      const { data } = await apiRequest<{ items: PermissionGrant[] }>(
        'management',
        '/session/permissions'
      )
      if (identityEpoch === fence && get().session?.id === session.id)
        set({ grants: data.items })
    } catch (error) {
      // A completed sign-in supersedes requests for the previous owner.
      if (identityEpoch !== fence && get().session && get().session?.id !== session.id) return
      throw error
    }
  },
}))

installSessionPort({
  getSession: () => useIdentitySession.getState().session,
  invalidateSession: (expectedId) =>
    useIdentitySession.getState().invalidateSession(expectedId),
})

export function allows(permission: string, tenantId?: string): boolean {
  const state = useIdentitySession.getState()
  return (
    state.session?.audience === 'management' &&
    state.grants.some(
      (grant) =>
        grant.status === 'active' &&
        (!grant.expires_at || Date.parse(grant.expires_at) > Date.now()) &&
        grant.permissions.includes(permission) &&
        (grant.scope === 'platform' ||
          (tenantId !== undefined && grant.tenant_id === tenantId))
    )
  )
}

export function hasIdentitySession() {
  const session = useIdentitySession.getState().session
  return !!session && Date.parse(session.expires_at) > Date.now()
}

export async function restoreBrowserSession(): Promise<IdentitySession | null> {
  let preferred: Audience = 'management'
  try {
    if (localStorage.getItem(audienceHintKey) === 'customer')
      preferred = 'customer'
  } catch {
    /* Only a non-sensitive audience hint is stored in JavaScript storage. */
  }
  const audiences: Audience[] = [
    preferred,
    preferred === 'management' ? 'customer' : 'management',
  ]
  for (const audience of audiences) {
    const signIn = signInInFlight
    if (signIn?.epoch === identityEpoch) return signIn.promise.catch(() => null)
    try {
      return await useIdentitySession.getState().restore(audience)
    } catch (error) {
      if (!(error instanceof ApiError) || error.status !== 401) throw error
    }
  }
  return null
}
