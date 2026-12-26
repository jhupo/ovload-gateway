import { z } from 'zod'
import i18n from '@/i18n'
import { sessionPort } from './session-port'
import { ApiError } from './errors'
import { transportRequest } from './transport'

const diagnosticSchema = z.object({
  probeId: z.string().nullish(),
  source: z.string().nullish(),
  upstreamStatus: z.number().int().nullish(),
  sendState: z.string().nullish(),
  gatewayErrorCode: z.string().nullish(),
  providerErrorCode: z.string().nullish(),
  providerErrorType: z.string().nullish(),
  upstreamBody: z.string().nullish(),
  upstreamContentType: z.string().nullish(),
})
const errorResponseSchema = diagnosticSchema.extend({ message: z.string().optional() })
const eventSchema = z.discriminatedUnion('type', [
  diagnosticSchema.extend({ type: z.literal('error'), error: z.string() }),
  z.object({ type: z.literal('test_start'), probeId: z.string() }),
  z.object({ type: z.literal('request') }),
  z.object({ type: z.literal('content'), text: z.string() }),
  z.object({ type: z.literal('image'), image_url: z.string() }),
  z.object({ type: z.literal('test_complete'), success: z.boolean() }),
])

export class AccountConnectionTestError extends Error {
  constructor(
    message: string,
    readonly diagnostic: z.infer<typeof diagnosticSchema>
  ) {
    super(message)
    this.name = 'AccountConnectionTestError'
  }
}

export async function testAccountConnection(
  accountId: string,
  model: string,
  signal: AbortSignal,
  onContent: (text: string) => void,
  options?: {
    mode?: 'regular' | 'compact'
    prompt?: string
    reasoningEffort?: string
    onImage?: (url: string) => void
    onEvent?: (type: string) => void
  }
): Promise<void> {
  const session = sessionPort().getSession()
  if (session?.audience !== 'management')
    throw new ApiError(
      401,
      'identity.unauthorized',
      i18n.t('upstreamAccounts.sessionChanged')
    )
  if (!session.csrf_token)
    throw new ApiError(
      401,
      'identity.unauthorized',
      i18n.t('upstreamAccounts.sessionChanged')
    )
  const response = await transportRequest({
    audience: 'platform',
    path: '/accounts/connection-test',
    method: 'POST',
    body: {
      accountId,
      modelId: model,
      mode: options?.mode ?? 'regular',
      ...(options?.prompt ? { prompt: options.prompt } : {}),
      ...(options?.reasoningEffort && options.reasoningEffort !== 'default'
        ? { reasoningEffort: options.reasoningEffort }
        : {}),
    },
    accept: 'text/event-stream',
    signal,
    timeoutMs: 600000,
  })
  if (response.status === 401)
    sessionPort().invalidateSession(session.id)
  if (
    !response.ok ||
    !response.body ||
    !response.headers.get('content-type')?.includes('text/event-stream')
  ) {
    const body = errorResponseSchema.safeParse(await response.json().catch(() => null))
    if (body.success) {
      const { message, ...diagnostic } = body.data
      throw new AccountConnectionTestError(
        message || response.statusText || i18n.t('upstreamAccounts.testFailed'),
        diagnostic
      )
    }
    throw new ApiError(
      response.status,
      'platform.connection_test',
      response.statusText || i18n.t('upstreamAccounts.testFailed')
    )
  }
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  let probeId: string | undefined
  try {
    while (true) {
      const { value, done } = await reader.read()
      if (sessionPort().getSession()?.id !== session.id)
        throw new Error(i18n.t('upstreamAccounts.sessionChanged'))
      buffer += decoder.decode(value, { stream: !done }).replace(/\r/g, '')
      if (buffer.length > 12 * 1024 * 1024)
        throw new Error(i18n.t('upstreamAccounts.testResponseLimit'))
      let boundary: number
      while ((boundary = buffer.indexOf('\n\n')) !== -1) {
        const frame = buffer.slice(0, boundary)
        buffer = buffer.slice(boundary + 2)
        const data = frame
          .split('\n')
          .filter((line) => line.startsWith('data:'))
          .map((line) => line.slice(5).trimStart())
          .join('\n')
        if (!data) continue
        let payload: unknown
        try {
          payload = JSON.parse(data)
        } catch (error) {
          if (!(error instanceof SyntaxError)) throw error
          throw new AccountConnectionTestError(i18n.t('upstreamAccounts.testInvalidResponse'), { probeId })
        }
        const result = eventSchema.safeParse(payload)
        if (!result.success)
          throw new AccountConnectionTestError(i18n.t('upstreamAccounts.testInvalidResponse'), { probeId })
        const event = result.data
        if (event.type === 'test_start') probeId = event.probeId
        if (event.type !== 'content') options?.onEvent?.(event.type)
        if (event.type === 'error') {
          const { type: _type, error, ...diagnostic } = event
          throw new AccountConnectionTestError(
            error || i18n.t('upstreamAccounts.testFailed'),
            { ...diagnostic, probeId: diagnostic.probeId ?? probeId }
          )
        }
        if (event.type === 'content' && event.text) onContent(event.text)
        if (event.type === 'image' && event.image_url) {
          const url = event.image_url
          const safe =
            /^data:image\/(png|jpeg|webp);base64,[A-Za-z0-9+/=]+$/.test(url) ||
            (() => {
              try {
                const parsed = new URL(url)
                return (
                  parsed.protocol === 'https:' &&
                  !parsed.username &&
                  !parsed.password
                )
              } catch {
                return false
              }
            })()
          if (!safe || url.length > 9 * 1024 * 1024)
            throw new Error(i18n.t('upstreamAccounts.testFailed'))
          options?.onImage?.(url)
        }
        if (event.type === 'test_complete' && event.success) return
      }
      if (done) {
        throw new AccountConnectionTestError(
          i18n.t('upstreamAccounts.testIncomplete'),
          { probeId }
        )
      }
    }
  } finally {
    await reader.cancel().catch(() => {})
    reader.releaseLock()
  }
}
