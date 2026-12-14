import { type ReactNode, useRef, useState } from 'react'
import { Link, useLocation, useNavigate } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { useBillingPages } from '@/components/layout/data/user-sidebar-data'
import { Main } from '@/components/layout/main'
import { UserOrders } from '@/features/user-orders'
import { UserSubscriptions } from '@/features/user-subscriptions'

export function BillingLayout({
  children,
  onPay,
}: {
  children: ReactNode
  onPay: (id: string) => void
}) {
  const { t } = useTranslation()
  const pages = useBillingPages()
  const navigate = useNavigate()
  const trigger = useRef<HTMLAnchorElement>(null)
  const pathname = useLocation({
    select: (location) => location.pathname.replace(/\/$/, ''),
  })
  const selected = pages.find((page) => page.url === pathname)
  // Keep the active view mounted until Radix finishes the exit animation.
  const [lastUrl, setLastUrl] = useState(selected?.url)
  if (selected && selected.url !== lastUrl) setLastUrl(selected.url)
  const dialogPage = selected ?? pages.find((page) => page.url === lastUrl)
  const close = () =>
    navigate({ to: '/user/recharge', replace: true, resetScroll: false })
  return (
    <Main fixed>
      <div
        data-slot='page-heading'
        className='flex min-w-0 flex-wrap items-center justify-between gap-2'
      >
        <h1 className='text-lg font-semibold min-[360px]:text-xl sm:text-2xl'>
          <span className='sm:hidden'>{t('userRecharge.mobileTitle')}</span>
          <span className='hidden sm:inline'>
            {t('userWorkspace.recharge')}
          </span>
        </h1>
        <nav
          aria-label={t('userWorkspace.recharge')}
          className='ms-auto flex items-center gap-1 max-[380px]:grid max-[380px]:w-full max-[380px]:grid-cols-2 sm:gap-2'
        >
          {pages.map(({ url, title, icon: Icon }) => (
            <Button
              key={url}
              asChild
              variant='ghost'
              size='sm'
              className='min-h-10 px-2 sm:min-h-8'
            >
              <Link
                to={url}
                resetScroll={false}
                aria-haspopup='dialog'
                onClick={(event) => {
                  trigger.current = event.currentTarget
                }}
              >
                <Icon className='hidden sm:block' />
                {title}
              </Link>
            </Button>
          ))}
        </nav>
      </div>
      <div className='min-h-0 min-w-0 flex-1 lg:overflow-y-auto'>
        {children}
      </div>
      <Dialog
        open={!!selected}
        onOpenChange={(open) => {
          if (!open) void close()
        }}
      >
        <DialogContent
          aria-describedby={undefined}
          fixedHeight
          className='min-w-0 p-4 sm:max-w-5xl sm:p-6'
          onOpenAutoFocus={(event) => {
            event.preventDefault()
            if (event.target instanceof HTMLElement) event.target.focus()
          }}
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            trigger.current?.focus({ preventScroll: true })
          }}
        >
          <DialogHeader className='shrink-0 pe-8 text-start'>
            <DialogTitle>{dialogPage?.title}</DialogTitle>
          </DialogHeader>
          <div className='flex min-h-0 flex-1 flex-col [@media(max-height:32rem)]:min-h-96'>
            {dialogPage?.url === '/user/orders' && (
              <UserOrders
                onPay={(id) => {
                  trigger.current = null
                  void close().then(() => onPay(id))
                }}
              />
            )}
            {dialogPage?.url === '/user/subscriptions' && <UserSubscriptions />}
          </div>
        </DialogContent>
      </Dialog>
    </Main>
  )
}
