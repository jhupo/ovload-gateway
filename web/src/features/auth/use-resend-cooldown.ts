import { useEffect, useState } from 'react'

export function useResendCooldown() {
  const [seconds, setSeconds] = useState(0)
  useEffect(() => {
    if (!seconds) return
    const timer = window.setTimeout(() => setSeconds(value => value - 1), 1000)
    return () => window.clearTimeout(timer)
  }, [seconds])
  return { seconds, start: () => setSeconds(60) }
}
