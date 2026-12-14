import { useTranslation } from 'react-i18next'
import { useTheme } from '@/context/theme-provider'
import { ThemeToggleIconButton } from '@/components/shadcn-space/toggle/toggle-01'

export function ThemeSwitch() {
  const { resolvedTheme, setTheme } = useTheme()
  const { t } = useTranslation()

  return (
    <ThemeToggleIconButton
      isDark={resolvedTheme === 'dark'}
      label={t('theme.toggle_theme')}
      onToggle={() => setTheme(resolvedTheme === 'dark' ? 'light' : 'dark')}
    />
  )
}
