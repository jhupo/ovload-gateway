import { ensureStepUp } from './step-up'
import { assertSessionOwner, sessionPort } from './session-port'
import { ApiError } from './errors'
import {
  consumeHumanToken,
  resetHumanVerification,
} from '@/lib/human-verification'

type TransportAudience = 'customer' | 'management' | 'platform'

type TransportRequest = {
  audience: TransportAudience
  path: string
  method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE'
  body?: unknown
  signal?: AbortSignal
  timeoutMs?: number
  accept?: string
  public?: boolean
  publicCache?: boolean
  revision?: number | string
  idempotencyKey?: string
  onDelivery?: (state: 'unsent' | 'dispatched') => void
}

function endpoint(audience: TransportAudience, path: string) {
  if (!path.startsWith('/') || path.startsWith('//'))
    throw new Error('API paths must be relative resource paths')
  return `${audience === 'platform' ? '/api/admin' : audience === 'management' ? '/api/admin/v1' : '/api/v1'}${path}`
}

export async function transportRequest({
  audience,
  path,
  method = 'GET',
  body,
  signal,
  timeoutMs = 15_000,
  accept = 'application/json',
  public: isPublic = false,
  publicCache = false,
  revision,
  idempotencyKey,
  onDelivery,
}: TransportRequest): Promise<Response> {
  const session = sessionPort().getSession()
  // Restoring the management session after a reload starts with the HttpOnly cookie.
  const restoringManagement =
    audience === 'management' &&
    session?.audience !== 'management' &&
    method === 'GET' &&
    ['/session', '/profile', '/session/permissions'].includes(path)
  if (!isPublic && !restoringManagement && audience !== 'customer' && session?.audience !== 'management')
    throw new ApiError(401, 'identity.unauthorized', 'Management session required')
  if (!isPublic && audience === 'customer' && method !== 'GET' && session?.audience !== 'customer')
    throw new ApiError(401, 'identity.unauthorized', 'Customer session required')
  const current = audience === 'customer'
    ? session?.audience === 'customer' ? session : null
    : session?.audience === 'management' ? session : null
  const csrf = isPublic || method === 'GET' ? undefined : current?.csrf_token
  const owner = isPublic ? undefined : current?.id
  if (!isPublic && method !== 'GET' && !csrf) {
    if (!isPublic && current?.id) sessionPort().invalidateSession(current.id)
    throw new ApiError(401, 'identity.unauthorized', 'Session expired', undefined, current?.id)
  }
  const headers = new Headers({ Accept: accept })
  if (body !== undefined)
    headers.set(
      'Content-Type',
      body instanceof Blob ? body.type || 'application/octet-stream' : 'application/json'
    )
  if (csrf) headers.set('X-CSRF-Token', csrf)
  if (revision !== undefined) {
    if (
      typeof revision === 'number' &&
      (!Number.isSafeInteger(revision) || revision < 1)
    )
      throw new ApiError(400, 'identity.invalid_input', 'Invalid revision')
    headers.set(
      'If-Match',
      typeof revision === 'number'
        ? `"${revision}"`
        : revision.trim().replace(/^W\//i, '')
    )
  }
  if (idempotencyKey) headers.set('Idempotency-Key', idempotencyKey)
  const human = isPublic && method !== 'GET' ? consumeHumanToken() : ''
  const cachePublicResponse = isPublic && method === 'GET' && publicCache
  if (human) headers.set('X-Turnstile-Token', human)
  try {
    const requestBody: BodyInit | undefined =
      body === undefined
        ? undefined
        : body instanceof Blob
          ? body
          : JSON.stringify(body)
    const url = endpoint(audience, path)
    const send = () => {
      const requestSignal = signal
        ? AbortSignal.any([signal, AbortSignal.timeout(timeoutMs)])
        : AbortSignal.timeout(timeoutMs)
      requestSignal.throwIfAborted()
      onDelivery?.('dispatched')
      return fetch(url, {
        method,
        headers,
        credentials: cachePublicResponse ? 'omit' : 'include',
        cache: cachePublicResponse ? 'default' : 'no-store',
        signal: requestSignal,
        body: requestBody,
      })
    }
    let response = await send()
    if (!isPublic && audience !== 'customer' && response.status === 403) {
      const challenge = await response.clone().json().catch(() => null)
      if (
        challenge?.error?.code === 'identity.step_up_required' ||
        challenge?.errorKey === 'identity.step_up_required'
      ) {
        onDelivery?.('unsent')
        signal?.throwIfAborted()
        assertSessionOwner(owner)
        await ensureStepUp()
        signal?.throwIfAborted()
        assertSessionOwner(owner)
        response = await send()
      }
    }
    assertSessionOwner(owner)
    // A wrong current password also returns 401. The form verifies the session separately.
    if (response.status === 401 && owner && path !== '/profile/password-change')
      sessionPort().invalidateSession(owner)
    return response
  } finally {
    if (isPublic && method !== 'GET') resetHumanVerification()
  }
}
