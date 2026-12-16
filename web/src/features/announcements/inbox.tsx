import { useState } from 'react'
import { Bell, ChevronRight } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { useIdentitySession } from '@/stores/identity-session'
import { useEngagement } from '@/hooks/use-engagement'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from '@/components/ui/dialog'
import { useRecordFormat } from '@/hooks/use-record-format'
import { QueryState } from '@/components/query-state'
import { Badge } from '@/components/ui/badge'
import { Table, TableHeader, TableBody, TableHead, TableRow, TableCell } from '@/components/ui/table'
import { AnnouncementContent } from './content'
import type { Announcement } from './data'

export function AnnouncementInbox() {
  const customer = useIdentitySession((s) => s.session?.audience === 'customer')
  if (!customer) return null
  return <CustomerInbox />
}

function CustomerInbox() {
  const { t } = useTranslation()
  const {
    data = [],
    execute, isPending, error, refresh,
    busy,
  } = useEngagement<Announcement[]>('announcements')
  const [open, setOpen] = useState(false)
  const [selected, setSelected] = useState<string | null>(null)
  const [dismissed, setDismissed] = useState<string[]>([])
  const { date } = useRecordFormat()
  const published = (a: Announcement) => a.startsAt && Date.parse(a.startsAt) > Date.parse(a.createdAt) ? a.startsAt : a.createdAt
  const latest = [...data].sort((a,b) => Date.parse(published(b)) - Date.parse(published(a))).slice(0, 10)
  const unread = latest.filter((a) => !a.read)
  const popup = data.find(
    (a) =>
      !a.read && a.delivery === 'popup' && !dismissed.includes(`${a.id}:${a.revision}`)
  )
  const item = open ? data.find((a) => a.id === selected) : popup
  const close = () => {
    if (item) setDismissed((ids) => [...ids, `${item.id}:${item.revision}`])
    setSelected(null)
  }
  return (
    <>
      <Button
        variant='ghost'
        size='icon'
        className='relative rounded-full'
        aria-label={t('workspaceUi.inbox')}
        onClick={() => setOpen(true)}
      >
        <Bell className='size-4' />
        {unread.length > 0 && (
          <span className='absolute top-1 right-1 size-2 rounded-full bg-primary' />
        )}
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className='flex max-h-[85dvh] flex-col gap-4 sm:max-w-2xl'>
          <DialogHeader>
            <DialogTitle>{t('workspaceUi.inbox')}</DialogTitle>
            <DialogDescription>{t('workspaceUi.latest')}</DialogDescription>
          </DialogHeader>
          <div className='min-h-0 overflow-auto rounded-lg border'>
            {isPending || error ? <QueryState error={error} retry={refresh} busy={isPending} /> : (
              <Table className='table-fixed'>
                <TableHeader className='bg-muted/50'>
                  <TableRow>
                    <TableHead>{t('announcements.subject')}</TableHead>
                    <TableHead className='w-24 sm:w-40'>{t('announcements.time')}</TableHead>
                    <TableHead className='w-20'>{t('announcements.status')}</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {latest.map((a) => (
                    <TableRow key={a.id} className='cursor-pointer' onClick={() => setSelected(a.id)}>
                      <TableCell>
                        <button type='button' className='flex w-full items-center gap-2 rounded-sm py-1 text-start font-medium focus-visible:ring-2 focus-visible:ring-ring'>
                          <span className='truncate'>{a.title}</span><ChevronRight className='size-3.5 shrink-0 text-muted-foreground' />
                        </button>
                      </TableCell>
                      <TableCell className='text-xs whitespace-normal text-muted-foreground tabular-nums'>
                        <time dateTime={published(a)}>{date(published(a))}</time>
                      </TableCell>
                      <TableCell><Badge variant={a.read ? 'outline' : 'secondary'} className={a.read ? 'text-muted-foreground' : 'bg-badge-info text-badge-info-foreground'}>{t(a.read ? 'workspaceUi.read' : 'workspaceUi.unread')}</Badge></TableCell>
                    </TableRow>
                  ))}
                  {!latest.length && <TableRow><TableCell colSpan={3} className='h-28 text-center text-muted-foreground'>{t('common.no_data')}</TableCell></TableRow>}
                </TableBody>
              </Table>
            )}
          </div>
        </DialogContent>
      </Dialog>
      <Dialog open={!!item} onOpenChange={(value) => { if (!value) close() }}>
        <DialogContent className='flex max-h-[85dvh] flex-col sm:max-w-2xl'>
          <DialogHeader>
            <DialogTitle className='wrap-anywhere'>{item?.title}</DialogTitle>
            <DialogDescription>{item && date(published(item))}</DialogDescription>
          </DialogHeader>
          <div className='min-h-0 overflow-y-auto border-t pt-4'>
            {item && <AnnouncementContent content={item.content} />}
          </div>
          {item && (
            <Button
              className='self-end'
              disabled={busy}
              onClick={() => {
                if (item.read) {
                  close()
                  return
                }
                void execute({
                  op: 'read_announcement',
                  id: item.id,
                  revision: item.revision,
                })
                  .then(close)
                  .catch(() => {})
              }}
            >
              {t('common.confirm')}
            </Button>
          )}
        </DialogContent>
      </Dialog>
    </>
  )
}
