import { useEffect, useId, useRef, useState, type MouseEvent } from 'react'
import { List } from 'lucide-react'
import type { TFunction } from 'i18next'
import type { LegalSection } from '@/api/legal'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle, SheetTrigger } from '@/components/ui/sheet'
import { normalizeLegalSearch } from './search-text'

type ContentsProps = {
  sections: LegalSection[]
  active: string
  progress: number
  t: TFunction
  onSelect: (id: string) => void
}

function SectionList({ sections, active, progress, t, onSelect }: ContentsProps) {
  const inputId = useId()
  const [filter, setFilter] = useState('')
  const term = normalizeLegalSearch(filter.trim())
  const visible = sections.filter(({ title }) => normalizeLegalSearch(title).includes(term))

  function select(event: MouseEvent<HTMLAnchorElement>, id: string) {
    if (event.button !== 0 || event.metaKey || event.altKey || event.ctrlKey || event.shiftKey) return
    event.preventDefault()
    onSelect(id)
  }

  return (
    <div className='legal-section-list'>
      <label className='sr-only' htmlFor={inputId}>{t('legal.filter')}</label>
      <Input
        id={inputId}
        type='search'
        placeholder={t('legal.filter')}
        value={filter}
        onChange={(event) => setFilter(event.currentTarget.value)}
      />
      <nav aria-label={t('legal.contents')} className='legal-section-scroll'>
        {visible.length ? (
          <ul>
            {visible.map(({ id, title, level }) => (
              <li key={id}>
                <a
                  href={`#${encodeURIComponent(id)}`}
                  aria-current={id === active ? 'location' : undefined}
                  className='legal-section-link'
                  data-level={level}
                  onClick={(event) => select(event, id)}
                >
                  {title}
                </a>
              </li>
            ))}
          </ul>
        ) : <p className='py-3 text-sm text-muted-foreground'>{t('legal.noSections')}</p>}
      </nav>
      <div className='legal-progress'>
        <span>{t('legal.progress')}</span>
        <span className='tabular-nums'>{progress}%</span>
        <div className='legal-progress-track' aria-hidden='true'>
          <div className='legal-progress-fill' style={{ transform: `scaleX(${progress / 100})` }} />
        </div>
      </div>
    </div>
  )
}

export function LegalDesktopContents(props: ContentsProps) {
  if (!props.sections.length) return null

  return (
    <aside className='legal-desktop-contents'>
      <h2 className='mb-3 text-sm font-semibold'>{props.t('legal.contents')}</h2>
      <SectionList {...props} />
    </aside>
  )
}

export function LegalMobileContents(props: ContentsProps) {
  const { sections, active, t, onSelect } = props
  const [open, setOpen] = useState(false)
  const trigger = useRef<HTMLButtonElement>(null)
  const sheet = useRef<HTMLDivElement>(null)
  const selected = useRef<string>(null)

  useEffect(() => {
    if (!open) return
    const desktop = window.matchMedia('(min-width: 75rem)')
    const closeOnDesktop = (event: MediaQueryListEvent) => {
      if (event.matches) setOpen(false)
    }
    desktop.addEventListener('change', closeOnDesktop)
    return () => desktop.removeEventListener('change', closeOnDesktop)
  }, [open])

  if (!sections.length) return null
  const activeIndex = Math.max(1, sections.findIndex(({ id }) => id === active) + 1)

  return (
    <Sheet open={open} onOpenChange={setOpen}>
      <SheetTrigger ref={trigger} asChild>
        <Button type='button' variant='ghost' className='legal-mobile-contents min-h-11'>
          <List aria-hidden='true' />
          {t('legal.contentsForHeading', { active: activeIndex, total: sections.length })}
        </Button>
      </SheetTrigger>
      <SheetContent
        ref={sheet}
        side='bottom'
        className='legal-contents-sheet rounded-t-2xl'
        onOpenAutoFocus={(event) => {
          const current = sheet.current?.querySelector<HTMLElement>('[aria-current="location"]')
          if (!current) return
          event.preventDefault()
          current.focus()
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          if (selected.current) {
            onSelect(selected.current)
            selected.current = null
          } else if (trigger.current?.getClientRects().length) {
            trigger.current.focus({ preventScroll: true })
          } else {
            document.querySelector<HTMLElement>('.legal-desktop-contents [aria-current="location"]')?.focus({ preventScroll: true })
          }
        }}
      >
        <SheetHeader className='pe-12 pb-0'>
          <SheetTitle>{t('legal.contents')}</SheetTitle>
          <SheetDescription>{t('legal.contentsHint')}</SheetDescription>
        </SheetHeader>
        <SectionList {...props} onSelect={(id) => { selected.current = id; setOpen(false) }} />
      </SheetContent>
    </Sheet>
  )
}
