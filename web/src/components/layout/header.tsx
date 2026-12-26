import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { SidebarTrigger } from '@/components/ui/sidebar'
import { LanguageSwitch } from '@/components/language-switch'
import { ThemeSwitch } from '@/components/theme-switch'
import { AnnouncementInbox } from '@/features/announcements/inbox'
import { ProfileDropdown } from '@/components/profile-dropdown'
import { SystemUpdateDialog } from './system-update-dialog'

type HeaderProps = React.HTMLAttributes<HTMLElement> & {
  fixed?: boolean
  ref?: React.Ref<HTMLElement>
}

export function Header({
  className,
  fixed = true,
  ...props
}: HeaderProps) {
  const [scrolled, setScrolled] = useState(false)
  const { t } = useTranslation()

  useEffect(() => {
    const onScroll = () => {
      const scrollTop =
        document.body.scrollTop || document.documentElement.scrollTop
      const next = scrollTop > 10
      setScrolled((prev) => (prev === next ? prev : next))
    }

    // Add scroll listener to the body
    document.addEventListener('scroll', onScroll, { passive: true })
    onScroll()

    // Clean up the event listener on unmount
    return () => document.removeEventListener('scroll', onScroll)
  }, [])

  return (
    <header
      className={cn(
        'z-50 min-h-16 shrink-0 border-b border-border/80 pt-[env(safe-area-inset-top,0px)]',
        fixed && 'header-fixed peer/header sticky top-0 w-full',
        scrolled && fixed ? 'shadow-sm' : 'shadow-none',
        'bg-background/95 backdrop-blur-xl supports-[backdrop-filter]:bg-background/80',
        className
      )}
      {...props}
    >
      <div className='relative flex h-16 items-center justify-end gap-2 px-4 sm:px-6'>
        <SidebarTrigger
          className="relative me-auto size-9 rounded-full before:absolute before:-inset-1 before:content-[''] lg:hidden"
          aria-label={t('admin.open_navigation')}
        />
        <SystemUpdateDialog />
        <AnnouncementInbox />
        <ThemeSwitch />
        <LanguageSwitch />
        <ProfileDropdown />
      </div>
    </header>
  )
}
