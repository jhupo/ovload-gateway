import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'

export function OrderShell({
  title,
  actions,
  children,
  fixed = false,
}: {
  title: string
  actions?: ReactNode
  children: ReactNode
  fixed?: boolean
}) {
  const { t } = useTranslation()
  return (
    <>
      <Header fixed className='bg-background' />
      <Main fixed={fixed} id='content' className='min-h-0'>
        <div
          data-slot='page-heading'
          className='flex shrink-0 flex-wrap items-center justify-between gap-3'
        >
          <div className='flex items-center gap-2'>
            <h1 className='text-2xl font-semibold tracking-tight'>
              {t(title)}
            </h1>
          </div>
          {actions}
        </div>
        {children}
      </Main>
    </>
  )
}
