import { useRef } from 'react'
import { Link } from '@tanstack/react-router'
import { Languages, Menu, Moon, Sun } from 'lucide-react'
import type { TFunction } from 'i18next'
import { legalLocaleSchema, type LegalLocale, type LegalReleaseSummary } from '@/api/legal'
import { Logo } from '@/assets/logo'
import { TabsUnderlineNav } from '@/components/shadcn-space/tabs/tabs-05'
import { ThemeSwitch } from '@/components/theme-switch'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { useTheme } from '@/context/theme-provider'
import type { LegalLocationSearch } from './location'
import { LegalSearch } from './search-dialog'

export function LegalTopbar({ brand, logo, documents, slug, search, t, revision, changeLocale }: {
  brand: string
  logo?: string | null
  documents: LegalReleaseSummary[]
  slug?: string
  search: LegalLocationSearch & { lang: LegalLocale }
  t: TFunction
  revision?: number
  changeLocale: (locale: LegalLocale) => boolean
}) {
  const { resolvedTheme, setTheme } = useTheme()
  const dark = resolvedTheme === 'dark'
  const ThemeIcon = dark ? Sun : Moon
  const chapterWillReceiveFocus = useRef(false)
  function restoreMenuFocus(event: Event) {
    if (chapterWillReceiveFocus.current) event.preventDefault()
    chapterWillReceiveFocus.current = false
  }
  const languageItems = (
    <DropdownMenuRadioGroup value={search.lang} onValueChange={(value) => {
      const language = legalLocaleSchema.safeParse(value)
      if (language.success) chapterWillReceiveFocus.current = changeLocale(language.data)
    }}>
      <DropdownMenuRadioItem value='zh' lang='zh' className='min-h-11'>{t('legal.languageZh')}</DropdownMenuRadioItem>
      <DropdownMenuRadioItem value='en' lang='en' className='min-h-11'>{t('legal.languageEn')}</DropdownMenuRadioItem>
    </DropdownMenuRadioGroup>
  )

  return (
    <header className='legal-topbar'>
      <div className='legal-topbar-inner'>
        <Link to={search.from === 'sign-up' ? '/sign-up' : '/sign-in'} className='legal-brand'>
          {logo ? <img src={logo} alt='' /> : <Logo aria-hidden='true' />}
          <span>{brand}</span>
        </Link>
        {!!documents.length && (
          <TabsUnderlineNav
            className='legal-topbar-nav border-b-0'
            value={slug}
            label={t('legal.documents')}
            items={documents.map((document) => ({ id: document.slug, label: document.title }))}
            renderLink={(item, children, selected) => (
              <Link
                to='/legal/$slug'
                params={{ slug: item.id }}
                search={search}
                resetScroll={false}
                activeOptions={{ exact: true }}
                aria-current={selected ? 'page' : undefined}
                onClick={(event) => {
                  if (event.button === 0 && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
                    window.scrollTo({ top: window.scrollY, behavior: 'instant' })
                  }
                }}
              >
                {children}
              </Link>
            )}
          />
        )}
        <div className='legal-header-tools'>
          <LegalSearch locale={search.lang} search={search} t={t} revision={revision} />
          <div className='legal-desktop-tools'>
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button variant='ghost' size='icon' className='size-11' aria-label={t('legal.language')} title={t('legal.language')}>
                  <Languages aria-hidden='true' />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align='end' onCloseAutoFocus={restoreMenuFocus} className='motion-reduce:animate-none'>{languageItems}</DropdownMenuContent>
            </DropdownMenu>
            <ThemeSwitch />
          </div>
          <div className='legal-mobile-tools'>
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button variant='ghost' size='icon' className='size-11' aria-label={t('legal.menu')}>
                  <Menu aria-hidden='true' />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align='end' onCloseAutoFocus={restoreMenuFocus} className='legal-mobile-menu motion-reduce:animate-none'>
                <DropdownMenuSub>
                  <DropdownMenuSubTrigger className='min-h-11'><Languages />{t('legal.language')}</DropdownMenuSubTrigger>
                  <DropdownMenuSubContent className='motion-reduce:animate-none'>{languageItems}</DropdownMenuSubContent>
                </DropdownMenuSub>
                <DropdownMenuItem className='min-h-11' onSelect={() => setTheme(dark ? 'light' : 'dark')}>
                  <ThemeIcon />{dark ? t('legal.light') : t('legal.dark')}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </div>
      </div>
    </header>
  )
}
