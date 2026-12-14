import { useEffect, useRef, useState } from 'react'
import { Download } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { observability } from '@/api/observability'
import { downloadBlob } from '@/lib/download'
import { allows, useIdentitySession } from '@/stores/identity-session'
import { Button } from '@/components/ui/button'

export function DiagnosticDownload({ id, owner }: { id: string; owner: string }) {
  const { t } = useTranslation()
  const controller = useRef<AbortController | null>(null)
  const [pending, setPending] = useState(false)
  useEffect(() => () => controller.current?.abort(), [])
  const download = async () => {
    if (controller.current) return
    const request = new AbortController()
    controller.current = request
    setPending(true)
    try {
      const archive = await observability.exportDiagnostics(id, request.signal)
      if (
        request.signal.aborted ||
        useIdentitySession.getState().session?.id !== owner ||
        !allows('usage.read')
      )
        return
      downloadBlob(`diagnostics-${id}.zip`, archive)
    } catch {
      if (
        !request.signal.aborted &&
        useIdentitySession.getState().session?.id === owner
      )
        toast.error(t('adminObservability.diagnosticExportFailed'), {
          id: 'usage-diagnostics-export',
        })
    } finally {
      if (controller.current === request) {
        controller.current = null
        if (!request.signal.aborted) setPending(false)
      }
    }
  }
  return (
    <Button
      size='icon'
      variant='ghost'
      className='size-8'
      disabled={pending}
      aria-label={t('adminObservability.exportDiagnostics')}
      title={t('adminObservability.exportDiagnostics')}
      onClick={() => void download()}
    >
      <Download className='size-3.5' />
    </Button>
  )
}
