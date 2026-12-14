import { ApiError } from './errors'
import {
  codeValue,
  localizeAdminError,
  stringValue,
} from './error-localization'
import { assertSessionOwner, sessionPort } from './session-port'
import { transportRequest } from './transport'

type PlatformRequestOptions = {
  method?: 'GET' | 'POST' | 'PATCH' | 'DELETE'
  body?: unknown
  signal?: AbortSignal
  timeoutMs?: number
  onDelivery?: (state: 'unsent' | 'dispatched') => void
}

export async function platformRequest<T>(
  path: string,
  options: PlatformRequestOptions = {}
): Promise<T> {
  const session = sessionPort().getSession()
  const response = await transportRequest({
    ...options,
    audience: 'platform',
    path,
  })
  return parsePlatformResponse<T>(response, session?.id)
}

export async function parsePlatformResponse<T>(
  response: Response,
  sessionId?: string
) {
  const payload: unknown = response.headers
    .get('Content-Type')
    ?.includes('application/json')
    ? await response.json()
    : undefined
  const envelope = payload as
    | {
        code?: number
        errorKey?: string
        params?: unknown
        message?: string
        data?: T
      }
    | undefined
  if (!response.ok || envelope?.code !== 200 || envelope.data === undefined) {
    throw new ApiError(
      response.ok ? 503 : response.status,
      `platform.${envelope?.code ?? 'unavailable'}`,
      localizeAdminError(
        codeValue(envelope?.code) ?? 'unavailable',
        response.ok ? 503 : response.status,
        stringValue(envelope?.message) ?? response.statusText,
        stringValue(envelope?.errorKey),
        envelope?.params
      ),
      response.headers.get('X-Request-Id') ?? undefined,
      sessionId
    )
  }
  assertSessionOwner(sessionId)
  return envelope.data
}
