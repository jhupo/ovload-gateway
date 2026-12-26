import { z } from 'zod'
import { platformRequest } from './platform-client'
import { sessionPort } from './session-port'

export const systemUpdateChannels = [
  'stable',
  'rc',
  'beta',
  'alpha',
  'exp',
] as const
const channel = z.enum(systemUpdateChannels)
const version = z.object({
  version: z.string(),
  gitSha: z.string(),
  buildTime: z.string(),
  deploymentMode: z.string(),
  deploymentModeLabel: z.string(),
  latestVersion: z.string(),
  hasUpdate: z.boolean(),
  updateWarning: z.string().nullable(),
})
const detail = z.object({
  policy: z.object({ channel }),
  currentVersion: z.string(),
  latestVersion: z.string(),
  hasUpdate: z.boolean(),
  notes: z.string().nullable(),
  releaseUrl: z.string().nullable(),
  updateSupported: z.boolean(),
  unsupportedReason: z.string().nullable(),
  warning: z.string().nullable(),
})
const operation = z.object({
  operationId: z.string().nullable(),
  kind: z.enum(['update', 'rollback', 'restart']).nullable(),
  status: z.enum(['idle', 'running', 'succeeded', 'failed']),
  message: z.string().nullable(),
  error: z.string().nullable(),
})
const status = z.object({
  needRestart: z.boolean().optional(),
  currentVersion: z.string().nullable().optional(),
  previousVersion: z.string().nullable(),
  operation,
})
const accepted = z.object({ operationId: z.string(), message: z.string() })
const restartPlan = z.object({
  targetVersion: z.string().nullable(),
  releaseManifestSha256: z.string().nullable(),
  configRevision: z.number().int().positive().max(Number.MAX_SAFE_INTEGER),
  incompatiblePlugins: z.array(z.object({
    instanceId: z.string(),
    name: z.string(),
    reason: z.string(),
  })),
})
const event = z.object({
  id: z.string(),
  operationId: z.string().nullable(),
  level: z.enum(['info', 'warning', 'success', 'error']),
  step: z.string().nullable(),
  message: z.string(),
  terminal: z.boolean(),
  progressPercent: z.number().int().min(0).max(100).nullable(),
  atDisplay: z.string(),
})

type RestartPlan = z.infer<typeof restartPlan>
export type SystemUpdateEvent = z.infer<typeof event>
export type SystemUpdateChannel = z.infer<typeof channel>

export const systemUpdateApi = {
  version: async (signal?: AbortSignal) =>
    version.parse(await platformRequest<unknown>('/system/version', { signal, timeoutMs: 40_000 })),
  detail: async ({
    channel,
    refresh = false,
    signal,
  }: {
    channel?: SystemUpdateChannel
    refresh?: boolean
    signal?: AbortSignal
  } = {}) => {
    const params = new URLSearchParams()
    if (channel) params.set('channel', channel)
    if (refresh) params.set('refresh', 'true')
    return detail.parse(
      await platformRequest<unknown>(
        params.size ? `/system/update/detail?${params}` : '/system/update/detail',
        { signal, timeoutMs: 40_000 }
      )
    )
  },
  status: async (signal?: AbortSignal) =>
    status.parse(await platformRequest<unknown>('/system/update/status', { signal })),
  update: async (targetVersion: string, channel: SystemUpdateChannel) =>
    accepted.parse(await platformRequest<unknown>('/system/update', {
      method: 'POST',
      body: { targetVersion, channel },
      timeoutMs: 40_000,
    })),
  rollback: async () =>
    accepted.parse(await platformRequest<unknown>('/system/rollback', { method: 'POST' })),
  restartCheck: async () =>
    restartPlan.parse(await platformRequest<unknown>('/system/restart/check')),
  restart: async (confirmation: RestartPlan) =>
    accepted.parse(await platformRequest<unknown>('/system/restart', {
      method: 'POST',
      body: { confirmation },
    })),
  events: (onEvent: (event: SystemUpdateEvent) => void) => {
    const sessionId = sessionPort().getSession()?.id
    // Cookie-authenticated, same-origin SSE reconnects when Compose replaces the gateway.
    const stream = new EventSource('/api/admin/system/update/events')
    stream.addEventListener('update', (message) => {
      if (sessionPort().getSession()?.id !== sessionId) {
        stream.close()
        return
      }
      if (!(message instanceof MessageEvent) || typeof message.data !== 'string')
        return
      try {
        const payload: unknown = JSON.parse(message.data)
        const parsed = event.safeParse(payload)
        if (parsed.success) onEvent(parsed.data)
      } catch (error) {
        if (!(error instanceof SyntaxError)) throw error
      }
    })
    return () => stream.close()
  },
  healthy: async (signal: AbortSignal) => {
    const response = await fetch('/healthz', {
      cache: 'no-store',
      signal: AbortSignal.any([signal, AbortSignal.timeout(2_000)]),
    })
    return response.status === 204
  },
}
