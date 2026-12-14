import type { RefObject } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Copy } from 'lucide-react'
import { toast } from 'sonner'
import { useTranslation } from 'react-i18next'
import { observability, type UsageRecord } from '@/api/observability'
import { useIdentitySession } from '@/stores/identity-session'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet'
import { QueryState } from '@/components/query-state'
import { DiagnosticDownload } from './diagnostic-download'
import { RequestDetailBody } from './request-detail-body'

export function RequestDetail({
  request,
  owner,
  canRead,
  onClose,
  returnFocus,
}: {
  request: Pick<UsageRecord, 'id' | 'errorCode' | 'errorMessage'> | null
  owner: string | undefined
  canRead: boolean
  onClose: () => void
  returnFocus: RefObject<HTMLButtonElement | null>
}) {
  const { t } = useTranslation()
  const id = request?.id ?? null
  const detail = useQuery({
    queryKey: ['admin-observability', owner, 'detail', id],
    queryFn: ({ signal }) => observability.detail(id!, signal),
    enabled: canRead && !!owner && !!id,
    retry: false,
  })
  return (
    <Sheet
      open={id !== null && canRead}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <SheetContent
        className='flex w-full flex-col gap-0 sm:max-w-[660px]'
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          if (returnFocus.current?.isConnected) returnFocus.current.focus()
        }}
      >
        <SheetHeader className='shrink-0 border-b px-5 py-4'>
          <SheetTitle>{t('usage.detail')}</SheetTitle>
          <SheetDescription className='sr-only'>
            {t('adminObservability.detailDescription')}
          </SheetDescription>
          <div className='flex items-center justify-between gap-2'>
            <span className='min-w-0 truncate font-mono text-xs text-muted-foreground'>
              {id}
            </span>
            <div className='flex shrink-0 items-center'>
              {id && owner && canRead && (
                <DiagnosticDownload
                  key={`${owner}:${id}`}
                  id={id}
                  owner={owner}
                />
              )}
              <Button
                size='icon'
                variant='ghost'
                className='size-8'
                aria-label={t('usage.copyId')}
                onClick={async () => {
                  if (!id) return
                  try {
                    await navigator.clipboard.writeText(id)
                    if (useIdentitySession.getState().session?.id === owner)
                      toast.success(t('usage.copied'))
                  } catch {
                    if (useIdentitySession.getState().session?.id === owner)
                      toast.error(t('usage.copyFailed'))
                  }
                }}
              >
                <Copy className='size-3.5' />
              </Button>
            </div>
          </div>
          {detail.data && (
            <div className='flex flex-wrap items-center gap-2 text-xs'>
              <Badge
                variant={
                  detail.data.logicalOutcome === 'succeeded'
                    ? 'success'
                    : 'destructive'
                }
              >
                {t(
                  `adminObservability.outcomes.${detail.data.logicalOutcome}`,
                  { defaultValue: detail.data.logicalOutcome }
                )}
              </Badge>
              <span className='font-mono'>
                {detail.data.model ?? '—'}
              </span>
              <span className='text-muted-foreground'>·</span>
              <span className='font-mono tabular-nums'>
                {detail.data.latencyMs === null
                  ? '—'
                  : `${detail.data.latencyMs}ms`}
              </span>
            </div>
          )}
        </SheetHeader>
        {detail.isError ? (
          <QueryState error={detail.error} retry={detail.refetch} busy={detail.isFetching} />
        ) : detail.data && request && canRead ? (
          <RequestDetailBody
            key={detail.data.id}
            record={detail.data}
            request={request}
            owner={owner}
          />
        ) : (
          <QueryState />
        )}
      </SheetContent>
    </Sheet>
  )
}
