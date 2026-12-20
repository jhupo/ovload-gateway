import { useCallback, useEffect, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { ApiError } from '@/api/errors'
import {
  siteSettingsApi,
  type SiteSettings,
  type SiteSettingsInput,
} from '@/api/site-settings'
import { useIdentitySession } from '@/stores/identity-session'
import { publishSiteIdentity } from '@/hooks/use-site-identity'
import { siteErrors, siteFields } from './validation'

const empty: SiteSettingsInput = {
  name: '',
  subtitle: '',
  support: '',
  endpoint: '',
}

const MAX_LOGO_BYTES = 300 * 1024

async function rasterizeSvg(file: File): Promise<File> {
  const text = await file.text()
  const xml = new DOMParser().parseFromString(text, 'image/svg+xml')
  const root = xml.documentElement
  if (
    xml.querySelector('parsererror') ||
    root.localName !== 'svg' ||
    root.namespaceURI !== 'http://www.w3.org/2000/svg'
  )
    throw new Error('Invalid SVG logo')

  const url = URL.createObjectURL(
    new Blob([text], { type: 'image/svg+xml;charset=utf-8' })
  )
  try {
    const image = new Image()
    image.src = url
    await image.decode()
    const { naturalWidth, naturalHeight } = image
    const size = 256
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = size
    const context = canvas.getContext('2d')
    if (!context || !naturalWidth || !naturalHeight)
      throw new Error('Cannot render SVG logo')
    const scale = size / Math.max(naturalWidth, naturalHeight)
    const width = naturalWidth * scale
    const height = naturalHeight * scale
    context.drawImage(
      image,
      (size - width) / 2,
      (size - height) / 2,
      width,
      height
    )
    const png = await new Promise<Blob | null>((resolve) =>
      canvas.toBlob(resolve, 'image/png')
    )
    if (!png || png.size > MAX_LOGO_BYTES)
      throw new Error('Invalid rasterized logo')
    return new File([png], 'logo.png', { type: 'image/png' })
  } finally {
    URL.revokeObjectURL(url)
  }
}

export function useSiteSettings(canManage: boolean) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const sessionId = useIdentitySession((state) => state.session?.id)
  const [snapshot, setSnapshot] = useState<SiteSettings | null>(null)
  const [draft, setDraft] = useState(empty)
  const [logoChange, setLogoChange] = useState<File | null | undefined>()
  const [preview, setPreview] = useState<string | null>(null)
  const [loading, setLoading] = useState(canManage)
  const [pending, setPending] = useState(false)
  const [loadFailed, setLoadFailed] = useState(false)
  const [issue, setIssue] = useState<'conflict' | 'saveUnconfirmed' | null>(
    null
  )
  const [errors, setErrors] = useState<
    Partial<Record<keyof SiteSettingsInput | 'logo', string>>
  >({})
  const request = useRef<AbortController | null>(null)
  const previewUrl = useRef<string | null>(null)
  const selection = useRef(0)
  const selecting = useRef(false)
  const [readingLogo, setReadingLogo] = useState(false)
  const formRef = useRef<HTMLFormElement>(null)
  const dirty =
    !!snapshot &&
    (JSON.stringify(siteFields(snapshot)) !== JSON.stringify(draft) ||
      logoChange !== undefined)

  const cancelSelection = useCallback(() => {
    selection.current++
    if (previewUrl.current) URL.revokeObjectURL(previewUrl.current)
    previewUrl.current = null
  }, [])

  const clearLogo = useCallback(() => {
    cancelSelection()
    selecting.current = false
    setReadingLogo(false)
    setPreview(null)
    setLogoChange(undefined)
  }, [cancelSelection])

  const apply = useCallback(
    (value: SiteSettings) => {
      publishSiteIdentity(queryClient, value)
      setSnapshot(value)
      setDraft(siteFields(value))
      clearLogo()
      setErrors({})
      setIssue(null)
    },
    [clearLogo, queryClient]
  )

  const load = useCallback(async () => {
    if (!canManage || request.current) return
    const controller = new AbortController()
    request.current = controller
    setLoading(true)
    setLoadFailed(false)
    try {
      const result = await siteSettingsApi.load(controller.signal)
      if (
        !controller.signal.aborted &&
        useIdentitySession.getState().session?.id === sessionId
      )
        apply(result)
    } catch {
      if (!controller.signal.aborted) {
        setLoadFailed(true)
      }
    } finally {
      if (request.current === controller) {
        request.current = null
        setLoading(false)
      }
    }
  }, [apply, canManage, sessionId])

  useEffect(() => {
    let disposed = false
    queueMicrotask(() => {
      if (!disposed) void load()
    })
    return () => {
      disposed = true
      request.current?.abort()
      request.current = null
      cancelSelection()
    }
  }, [load, cancelSelection])

  function reset() {
    if (issue) {
      clearLogo()
      setErrors({})
      void load()
      return
    }
    if (snapshot) setDraft(siteFields(snapshot))
    clearLogo()
    setErrors({})
  }

  async function selectLogo(file?: File) {
    if (!file || pending || loading || issue || !snapshot) return
    const current = ++selection.current
    selecting.current = true
    setReadingLogo(true)
    try {
      if (!file.size || file.size > MAX_LOGO_BYTES)
        throw new Error('Invalid logo')
      const svg =
        file.type === 'image/svg+xml' || /\.svg$/i.test(file.name)
      let upload = file
      if (svg) {
        upload = await rasterizeSvg(file)
      } else {
        if (!['image/png', 'image/jpeg'].includes(file.type))
          throw new Error('Invalid logo')
        const bytes = new Uint8Array(await file.slice(0, 12).arrayBuffer())
        const valid =
          file.type === 'image/png'
            ? [137, 80, 78, 71, 13, 10, 26, 10].every(
                (byte, index) => bytes[index] === byte
              )
            : bytes[0] === 255 && bytes[1] === 216 && bytes[2] === 255
        if (!valid) throw new Error('Invalid logo')
      }
      if (current !== selection.current) return
      if (previewUrl.current) URL.revokeObjectURL(previewUrl.current)
      const url = URL.createObjectURL(upload)
      previewUrl.current = url
      setPreview(url)
      setLogoChange(upload)
      setErrors((previous) => ({ ...previous, logo: undefined }))
    } catch {
      if (current !== selection.current) return
      setErrors((previous) => ({ ...previous, logo: 'logoError' }))
      toast.error(t('generalSettings.logoError'), {
        id: 'site-settings-validation',
      })
      formRef.current?.querySelector<HTMLButtonElement>('#site-logo')?.focus()
    } finally {
      if (current === selection.current) {
        selecting.current = false
        setReadingLogo(false)
      }
    }
  }

  function removeLogo() {
    clearLogo()
    setLogoChange(snapshot?.logo_url ? null : undefined)
    setErrors((previous) => ({ ...previous, logo: undefined }))
  }

  async function save() {
    if (
      !snapshot ||
      !dirty ||
      !canManage ||
      request.current ||
      selecting.current ||
      issue ||
      loadFailed
    )
      return
    const invalid = siteErrors(draft)
    setErrors(invalid)
    const first = Object.keys(invalid)[0] as keyof SiteSettingsInput | undefined
    if (first) {
      toast.error(t(`generalSettings.${invalid[first]}`), {
        id: 'site-settings-validation',
      })
      requestAnimationFrame(() =>
        formRef.current
          ?.querySelector<HTMLInputElement>(`[name="${first}"]`)
          ?.focus()
      )
      return
    }
    const controller = new AbortController()
    request.current = controller
    setPending(true)
    const active = () =>
      !controller.signal.aborted &&
      useIdentitySession.getState().session?.id === sessionId
    try {
      let current = snapshot
      if (JSON.stringify(siteFields(snapshot)) !== JSON.stringify(draft)) {
        current = await siteSettingsApi.update(
          draft,
          current.revision,
          controller.signal
        )
        if (!active()) return
        // Each confirmed write advances the baseline, even if the next write fails.
        setSnapshot(current)
        publishSiteIdentity(queryClient, current)
      }
      if (logoChange !== undefined) {
        current = await siteSettingsApi.replaceLogo(
          logoChange,
          current.revision,
          controller.signal
        )
        if (!active()) return
      }
      apply(current)
      toast.success(t('generalSettings.saved'))
    } catch (error) {
      if (!active()) return
      if (error instanceof ApiError && error.status === 409) {
        setIssue('conflict')
        toast.error(t('generalSettings.conflict'), { id: 'site-settings-save' })
      } else if (!(error instanceof ApiError) || error.status >= 500) {
        setIssue('saveUnconfirmed')
        toast.error(t('generalSettings.saveUnconfirmed'), {
          id: 'site-settings-save',
        })
      } else toast.error(error.message, { id: 'site-settings-save' })
    } finally {
      if (!controller.signal.aborted) setPending(false)
      if (request.current === controller) request.current = null
    }
  }

  function update(key: keyof SiteSettingsInput, value: string) {
    setDraft((previous) => ({ ...previous, [key]: value }))
    setErrors((previous) => ({ ...previous, [key]: undefined }))
  }

  return {
    draft,
    errors,
    formRef,
    dirty,
    loading,
    pending,
    loadFailed,
    issue,
    readingLogo,
    ready: !!snapshot,
    logo: logoChange === undefined ? snapshot?.logo_url : preview,
    update,
    load,
    selectLogo,
    removeLogo,
    reset,
    save,
  }
}
