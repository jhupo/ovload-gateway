import { useEffect, useState, type RefObject } from 'react'
import type { LegalRelease } from '@/api/legal'

export function legalScrollBehavior() {
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth'
}

export function focusLegalHeading(id: string, behavior: ScrollBehavior = 'instant') {
  const target = document.getElementById(id) ?? document.getElementById('_legal-title')
  target?.focus({ preventScroll: true })
  target?.scrollIntoView({ block: 'start', inline: 'nearest', behavior })
}

export function useReadingPosition(main: RefObject<HTMLElement | null>, release: LegalRelease) {
  const [position, setPosition] = useState({ active: '', progress: 0, atTop: true })

  useEffect(() => {
    const article = main.current
    if (!article) return
    const headings = release.sections.flatMap(({ id }) => {
      const heading = document.getElementById(id)
      return heading && article.contains(heading) ? [heading] : []
    })
    const stickyHeader = document.querySelector('.legal-topbar')
    const prose = article.querySelector('.legal-prose')
    const readingActions = article.parentElement?.querySelector('.legal-reader-actions')
    let frame = 0

    const update = () => {
      frame = 0
      const articleBounds = article.getBoundingClientRect()
      const headerBottom = stickyHeader?.getBoundingClientRect().bottom ?? 0
      const readingLine = headerBottom + 24
      const viewportBottom = readingActions && getComputedStyle(readingActions).position === 'sticky'
        ? Math.min(readingActions.getBoundingClientRect().top, window.innerHeight)
        : window.innerHeight
      const bottom = prose?.getBoundingClientRect().bottom ?? articleBounds.bottom
      const scrollable = bottom - articleBounds.top - viewportBottom + readingLine
      const progress = scrollable > 0
        ? Math.round(100 * Math.min(1, Math.max(0, (readingLine - articleBounds.top) / scrollable)))
        : bottom <= viewportBottom ? 100 : 0
      const atTop = window.scrollY < 8
      let active = headings[0]?.id ?? ''
      for (const heading of headings) {
        if (heading.getBoundingClientRect().top > readingLine) break
        active = heading.id
      }
      setPosition((previous) => previous.active === active && previous.progress === progress && previous.atTop === atTop
        ? previous : { active, progress, atTop })
    }

    const queue = () => {
      if (!frame) frame = requestAnimationFrame(update)
    }

    const resize = new ResizeObserver(queue)
    resize.observe(article)
    if (stickyHeader) resize.observe(stickyHeader)
    if (readingActions) resize.observe(readingActions)
    window.addEventListener('scroll', queue, { passive: true })
    window.addEventListener('resize', queue)
    queue()

    return () => {
      cancelAnimationFrame(frame)
      resize.disconnect()
      window.removeEventListener('scroll', queue)
      window.removeEventListener('resize', queue)
    }
  }, [main, release])

  return position
}
