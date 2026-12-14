import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'

export function useExportAction() {
  const { t } = useTranslation()
  const controller = useRef<AbortController | null>(null)
  const [exporting, setExporting] = useState(false)

  useEffect(() => () => controller.current?.abort(), [])

  async function run(exportFile: (signal: AbortSignal) => Promise<void>) {
    if (controller.current) {
      controller.current.abort()
      return
    }
    const current = new AbortController()
    controller.current = current
    setExporting(true)
    try {
      await exportFile(current.signal)
    } catch (error) {
      if (!current.signal.aborted)
        toast.error(error instanceof Error ? error.message : t('auth.error'))
    } finally {
      controller.current = null
      setExporting(false)
    }
  }

  return { exporting, run }
}
