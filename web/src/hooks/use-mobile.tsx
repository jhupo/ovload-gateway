import * as React from 'react'

export function useIsMobile(breakpoint = 768) {
  const query = `(width < ${breakpoint}px)`
  return React.useSyncExternalStore(
    (callback) => {
      const mql = window.matchMedia(query)
      mql.addEventListener('change', callback)
      return () => mql.removeEventListener('change', callback)
    },
    () => window.matchMedia(query).matches,
    () => false
  )
}
