import { Headset, BookOpen, Copy, ExternalLink } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Link, Outlet } from '@tanstack/react-router'
import { Header } from './header'

export function UserLayout() {
  return (
    <>
      <Header
        fixed
        className='bg-background'
        data-testid='user-workspace-header'
      />
      <Outlet />
      <SupportButton />
    </>
  )
}

function SupportButton() {
  const { t } = useTranslation()
  const contact = useSiteIdentity().data?.support?.trim()
  const href = contact && (/^https?:\/\/\S+$/i.test(contact) ? contact :
    /^[\w.+-]+@[\w.-]+\.[a-z]{2,}$/i.test(contact) ? `mailto:${contact}` : null)
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button size='icon' aria-label={t('workspaceUi.contact')} title={t('workspaceUi.contact')}
          className='fixed end-4 bottom-[calc(4.5rem+env(safe-area-inset-bottom))] z-30 size-11 rounded-full shadow-lg ring-4 ring-background/80 sm:end-6 sm:bottom-16'>
          <Headset className='size-5' />
        </Button>
      </PopoverTrigger>
      <PopoverContent align='end' side='top' sideOffset={10} className='w-72 max-w-[90vw] space-y-3'>
        <div className='flex items-center gap-2 text-sm font-semibold'><Headset className='size-4' />{t('workspaceUi.contact')}</div>
        {contact && <div className='flex items-center gap-2 rounded-md bg-muted/60 p-2 text-sm'>
          {href ? <a href={href} target='_blank' rel='noopener noreferrer' className='flex min-w-0 flex-1 items-center gap-2 wrap-anywhere hover:underline'>{contact}<ExternalLink className='size-4 shrink-0'/></a> : <span className='min-w-0 flex-1 wrap-anywhere'>{contact}</span>}
          <Button variant='ghost' size='icon-sm' aria-label={t('workspaceUi.copy')} onClick={() => void navigator.clipboard.writeText(contact).then(() => toast.success(t('helpCenter.copied'))).catch(() => toast.error(t('helpCenter.copyFailed')))}><Copy /></Button>
        </div>}
        <Button variant='outline' asChild className='w-full'><Link to='/user/developer'><BookOpen />{t('helpCenter.title')}</Link></Button>
      </PopoverContent>
    </Popover>
  )
}
