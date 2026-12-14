import { useEffect } from 'react'
import { toast, Toaster as Sonner, ToasterProps } from 'sonner'
import { useTheme } from '@/context/theme-provider'
import { useIsMobile } from '@/hooks/use-mobile'

export function Toaster({ ...props }: ToasterProps) {
  const { theme = 'system' } = useTheme()
  const isMobile = useIsMobile()
  useEffect(() => {
    // Native validation fires once per invalid control, including in portalled dialogs.
    function onInvalid(event: Event) {
      const field = event.target
      if (!(field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement || field instanceof HTMLSelectElement)) return
      if (!field.form || event.defaultPrevented) return
      event.preventDefault()
      if (field !== field.form.querySelector('input:invalid, textarea:invalid, select:invalid')) return
      field.focus()
      toast.error(field.validationMessage, { id: 'form-validation' })
    }
    document.addEventListener('invalid', onInvalid, true)
    return () => document.removeEventListener('invalid', onInvalid, true)
  }, [])
  const bottomOffset = isMobile
    ? 'calc(var(--toast-mobile-clearance, 5rem) + env(safe-area-inset-bottom))'
    : 24

  return (
    <Sonner
      theme={theme as ToasterProps['theme']}
      className='toaster group [&_[data-sonner-toast]]:pointer-events-auto [&_div[data-content]]:w-full'
      style={
        {
          '--normal-bg': 'var(--popover)',
          '--normal-text': 'var(--popover-foreground)',
          '--normal-border': 'var(--border)',
        } as React.CSSProperties
      }
      {...props}
      position='bottom-right'
      offset={{ bottom: bottomOffset, right: 24, left: 24 }}
      mobileOffset={{
        bottom: bottomOffset,
        right: 16,
        left: 16,
      }}
    />
  )
}
