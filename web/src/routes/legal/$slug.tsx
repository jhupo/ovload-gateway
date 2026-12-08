import { createFileRoute } from '@tanstack/react-router'
import { LegalDocumentPage } from '@/features/legal/legal-document-page'

export const Route = createFileRoute('/legal/$slug')({
  component: LegalRoute,
})

function LegalRoute() {
  const { slug } = Route.useParams()
  return <LegalDocumentPage slug={slug} />
}
