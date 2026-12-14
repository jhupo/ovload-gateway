import { createFileRoute, useMatch } from '@tanstack/react-router'
import { LegalDocumentPage } from '@/features/legal/legal-document-page'
import { validateLegalSearch } from '@/features/legal/location'

export const Route = createFileRoute('/legal')({
  validateSearch: validateLegalSearch,
  component: LegalReader,
})

function LegalReader() {
  const search = Route.useSearch()
  const current = useMatch({
    from: '/legal/$slug',
    shouldThrow: false,
    select: ({ params, pathname }) => ({ slug: params.slug, pathname }),
    structuralSharing: true,
  })
  const archive = useMatch({
    from: '/legal/$slug_/versions/$releaseId',
    shouldThrow: false,
    select: ({ params, pathname }) => ({ slug: params.slug, releaseId: params.releaseId, pathname }),
    structuralSharing: true,
  })

  // Each child loader prepares its document for the same mounted reader.
  return <LegalDocumentPage slug={archive?.slug ?? current?.slug} releaseId={archive?.releaseId} pathname={archive?.pathname ?? current?.pathname ?? '/legal'} search={search} />
}
