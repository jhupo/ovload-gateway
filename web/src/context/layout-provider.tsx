import { createContext, useContext, useState } from 'react'
import { getCookie } from '@/lib/cookies'

type Collapsible = 'offcanvas' | 'icon' | 'none'
type Variant = 'inset' | 'sidebar' | 'floating'

type LayoutContextType = {
  collapsible: Collapsible
  variant: Variant
}

const LayoutContext = createContext<LayoutContextType | null>(null)

type LayoutProviderProps = {
  children: React.ReactNode
}

export function LayoutProvider({ children }: LayoutProviderProps) {
  const [contextValue] = useState<LayoutContextType>(() => {
    const collapsible = getCookie('layout_collapsible')
    const variant = getCookie('layout_variant')
    return {
      collapsible: collapsible === 'offcanvas' || collapsible === 'none' ? collapsible : 'icon',
      variant: variant === 'sidebar' || variant === 'floating' ? variant : 'inset',
    }
  })

  return <LayoutContext value={contextValue}>{children}</LayoutContext>
}

// eslint-disable-next-line react-refresh/only-export-components
export function useLayout() {
  const context = useContext(LayoutContext)
  if (!context) {
    throw new Error('useLayout must be used within a LayoutProvider')
  }
  return context
}
