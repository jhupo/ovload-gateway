import { createFileRoute, Navigate } from '@tanstack/react-router'

export const Route = createFileRoute('/_authenticated/legal-settings')({
  component: LegalSettingsRedirect,
})

function LegalSettingsRedirect() {
  return (
    <Navigate
      to='/general-settings'
      search={{ tab: 'legal' }}
      replace
    />
  )
}
