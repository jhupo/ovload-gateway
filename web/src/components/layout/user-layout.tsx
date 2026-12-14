import { Outlet } from '@tanstack/react-router'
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
    </>
  )
}
