import { useEffect, useState } from 'react'
import { DirectionProvider as RdxDirProvider } from '@radix-ui/react-direction'
import { getCookie } from '@/lib/cookies'

export function DirectionProvider({ children }: { children: React.ReactNode }) {
  const [dir] = useState<'ltr' | 'rtl'>(() => getCookie('dir') === 'rtl' ? 'rtl' : 'ltr')

  useEffect(() => {
    const htmlElement = document.documentElement
    htmlElement.setAttribute('dir', dir)
  }, [dir])

  return <RdxDirProvider dir={dir}>{children}</RdxDirProvider>
}
