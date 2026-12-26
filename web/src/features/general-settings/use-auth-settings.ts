import { useEffect, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { authSettingsApi, type AuthSettings } from '@/api/auth-settings'
import { ApiError } from '@/api/errors'
import { parseEmailWhitelist } from './login'
import { authSettingsErrors } from './validation'

function normalizeUsdInput(value: string | null | undefined): string {
  return value?.includes('.')
    ? value.replace(/0+$/, '').replace(/\.$/, '')
    : value ?? ''
}

export function useAuthSettings(canManage: boolean) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const [emailWhitelist, setEmailWhitelist] = useState('')
  const [snapshot, setSnapshot] = useState<AuthSettings | null>(null)
  const [draft, setDraft] = useState<AuthSettings | null>(null)
  const [loading, setLoading] = useState(false)
  const [pending, setPending] = useState(false)
  const [loadFailed, setLoadFailed] = useState(false)
  const [issue, setIssue] = useState<string | null>(null)
  const [validated, setValidated] = useState(false)
  const formRef = useRef<HTMLFormElement>(null)
  const validation =
    validated && draft ? authSettingsErrors(draft, emailWhitelist) : {}
  const errors = Object.fromEntries(
    Object.entries(validation).map(([key, error]) => [
      key,
      t('generalSettings.' + error),
    ])
  )
  const request = useRef<AbortController | null>(null)
  const loaded = useRef(false)
  const dirty =
    JSON.stringify(snapshot) !== JSON.stringify(draft) ||
    emailWhitelist !== (snapshot?.allowed_domains.join('\n') ?? '')
  async function load() {
    if (!canManage || request.current) return
    const controller = new AbortController()
    request.current = controller
    setLoading(true)
    try {
      const stored = await authSettingsApi.load(controller.signal)
      if (controller.signal.aborted) return
      const value = { ...stored, gift_usd: normalizeUsdInput(stored.gift_usd) }
      setSnapshot(value)
      loaded.current = true
      setEmailWhitelist(value.allowed_domains.join('\n'))
      setDraft(value)
      setLoadFailed(false)
      setIssue(null)
      setValidated(false)
    } catch {
      if (!controller.signal.aborted) setLoadFailed(true)
    } finally {
      setLoading(false)
      if (request.current === controller) request.current = null
    }
  }
  useEffect(() => {
    let disposed = false
    queueMicrotask(() => {
      if (!disposed && !loaded.current) void load()
    })
    return () => {
      disposed = true
      request.current?.abort()
      request.current = null
    }
  }, [canManage]) // eslint-disable-line react-hooks/exhaustive-deps
  function prepareSave(whitelist = emailWhitelist) {
    if (
      !draft ||
      (!dirty && whitelist === emailWhitelist) ||
      !canManage ||
      request.current ||
      issue ||
      loadFailed
    )
      return
    setValidated(true)
    const invalid = authSettingsErrors(draft, whitelist)
    const first = Object.keys(invalid)[0]
    if (first) {
      toast.error(t('generalSettings.' + invalid[first]), {
        id: 'auth-settings-validation',
      })
      requestAnimationFrame(() =>
        formRef.current
          ?.querySelector<HTMLElement>(`[name="${first}"]`)
          ?.focus()
      )
      return
    }
    const allowedDomains = parseEmailWhitelist(whitelist)!.sort()
    return (notify = true) => save({ ...draft, allowed_domains: allowedDomains }, notify)
  }

  async function save(next: AuthSettings, notify: boolean) {
    const controller = new AbortController()
    request.current = controller
    setPending(true)
    try {
      const stored = await authSettingsApi.update(next, controller.signal)
      if (controller.signal.aborted) return false
      const value = { ...stored, gift_usd: normalizeUsdInput(stored.gift_usd) }
      setSnapshot(value)
      setDraft(value)
      setEmailWhitelist(value.allowed_domains.join('\n'))
      setValidated(false)
      await client.invalidateQueries({ queryKey: ['registration-policy'] })
      if (controller.signal.aborted) return false
      if (notify) toast.success(t('generalSettings.saved'))
      return true
    } catch (e) {
      if (!controller.signal.aborted) {
        if (e instanceof ApiError && e.status === 409) {
          setIssue('conflict')
          return false
        }
        if (!(e instanceof ApiError) || e.status >= 500) {
          try {
            const current = await authSettingsApi.load(controller.signal)
            if (controller.signal.aborted) return false
            if (current.revision !== next.revision) {
              setIssue('conflict')
              return false
            }
          } catch {
            if (!controller.signal.aborted) setIssue('saveUnconfirmed')
            return false
          }
        }
        toast.error(e instanceof Error ? e.message : t('auth.error'), {
          id: 'auth-settings-save',
        })
      }
      return false
    } finally {
      setPending(false)
      if (request.current === controller) request.current = null
    }
  }
  return {
    draft,
    setDraft,
    emailWhitelist,
    setEmailWhitelist,
    dirty,
    loading,
    pending,
    loadFailed,
    issue,
    errors,
    formRef,
    ready: !!snapshot,
    load,
    prepareSave,
    save: () => prepareSave()?.(),
    reset: () => {
      if (!request.current) {
        if (issue) {
          void load()
          return
        }
        setDraft(snapshot)
        setEmailWhitelist(snapshot?.allowed_domains.join('\n') ?? '')
        setValidated(false)
      }
    },
  }
}
