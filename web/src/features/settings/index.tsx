import { useState } from 'react'
import { Link, Outlet, useLocation } from '@tanstack/react-router'
import { UserRound } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { useUserWorkspace } from '@/hooks/use-user-workspace'
import { Button } from '@/components/ui/button'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { TabsUnderlineNav } from '@/components/shadcn-space/tabs/tabs-05'
import { SettingsActionTargetContext } from './action-target'
import { useUserSettingsItems } from '@/components/layout/data/user-settings-items'

export function Settings() {
  const { t } = useTranslation()
  const user = useUserWorkspace()
  const userSettingsItems = useUserSettingsItems()
  const pathname = useLocation({ select: (location) => location.pathname })
  const active =
    userSettingsItems.find(
      (item) => pathname === item.url || pathname === `${item.url}/`
    ) ?? userSettingsItems[0]
  const [actionTarget, setActionTarget] = useState<HTMLDivElement | null>(null)
  return (
    <SettingsActionTargetContext value={actionTarget}>
      {!user && (
        <Header fixed className='bg-background' />
      )}
      <Main id='content' fixed>
        <div
          data-slot='page-heading'
          className='grid min-w-0 shrink-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-2 sm:gap-3'
        >
          <div className='flex min-w-0 flex-wrap items-center gap-3'>
            <h1 className='flex min-h-9 items-center text-xl font-semibold sm:text-2xl'>
              {t('personalProfile.settingsTitle')}
            </h1>
          </div>
          <div
            ref={setActionTarget}
            className='ms-auto flex shrink-0 gap-2 empty:hidden max-sm:[&>button]:px-2 max-sm:[&>button_svg]:hidden'
          />
        </div>
        <div className='flex min-h-0 min-w-0 flex-1 flex-col gap-4 @4xl/content:flex-row @4xl/content:gap-8'>
          {user ? (
            <>
              <nav
                className='hidden w-52 shrink-0 flex-col gap-1 border-e pe-4 @4xl/content:flex'
                aria-label={t('personalProfile.settingsTitle')}
              >
                {userSettingsItems.map(({ id, label, url, icon: Icon }) => (
                  <Button key={id} asChild variant={id === active.id ? 'secondary' : 'ghost'} className='justify-start'>
                    <Link to={url} aria-current={id === active.id ? 'page' : undefined}>
                      <Icon aria-hidden='true' />
                      {label}
                    </Link>
                  </Button>
                ))}
              </nav>
              <TabsUnderlineNav
                className='shrink-0 @4xl/content:hidden'
                value={active.id}
                label={t('personalProfile.settingsTitle')}
                items={userSettingsItems}
                renderLink={(item, children, selected) => (
                  <Link to={item.url} activeOptions={{ exact: true }} aria-current={selected ? 'page' : undefined}>
                    {children}
                  </Link>
                )}
              />
            </>
          ) : (
            <div className='flex items-center gap-2 text-sm text-muted-foreground md:hidden'>
              <UserRound className='size-4' aria-hidden='true' />
              {t('personalProfile.title')}
            </div>
          )}
          <div className='flex min-h-0 min-w-0 flex-1 flex-col'>
            <Outlet />
          </div>
        </div>
      </Main>
    </SettingsActionTargetContext>
  )
}
