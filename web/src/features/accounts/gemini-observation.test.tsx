import { expect, test } from 'vitest'
import { render } from 'vitest-browser-react'
import { GeminiObservation } from './gemini-observation'
import { GroupCatalogResult } from './gemini-group-catalog'

const formatDate = (value: string | null) => value ?? '—'

test('keeps the last confirmed plan and distinguishes discovered from selectable models', async () => {
  const screen = await render(
    <GeminiObservation
      observation={{
        planObservation: {
          paidTier: 'Google AI Pro',
          currentTier: 'Student',
          observedAt: '2026-12-01T08:00:00Z',
        },
        planRefreshFailed: true,
        catalogObservation: { discoveredModelIds: ['a', 'b'], selectableModelIds: ['b'] },
      }}
      catalogObservedAt='2026-12-02T09:00:00Z'
      formatDate={formatDate}
    />
  )
  await expect.element(screen.getByRole('status')).toHaveTextContent(/last confirmed/i)
  await expect.element(screen.getByText('Google AI Pro')).toBeVisible()
  await expect.element(screen.getByText('2026-12-01T08:00:00Z')).toBeVisible()
  await expect.element(screen.getByText(/2026-12-02T09:00:00Z/)).toBeVisible()
  await screen.getByText('Discovered models (2)').click()
  await screen.getByText('Selectable models (1)').click()
  const lists = screen.container.querySelectorAll('ul')
  expect(Array.from(lists[0].children, (item) => item.textContent)).toEqual(['a', 'b'])
  expect(Array.from(lists[1].children, (item) => item.textContent)).toEqual(['b'])
})

test('distinguishes a first plan refresh failure and an unobserved catalog', async () => {
  const screen = await render(
    <GeminiObservation
      observation={{ planObservation: null, planRefreshFailed: true, catalogObservation: null }}
      catalogObservedAt={null}
      formatDate={formatDate}
    />
  )
  await expect.element(screen.getByRole('status')).toHaveTextContent(/no confirmed plan/i)
  await expect.element(screen.getByText(/no model catalog observation/i)).toBeVisible()
  expect(screen.container.querySelector('details')).toBeNull()
})

test('retains exact model evidence and its original timestamp after a denied refresh', async () => {
  const screen = await render(
    <GeminiObservation
      observation={{
        planObservation: null,
        planRefreshFailed: false,
        catalogObservation: {
          observedAt: '2026-12-02T08:00:00Z',
          discoveredModelIds: ['exact-id'],
          selectableModelIds: [],
          decisions: [{
            id: 'exact-id', displayName: null, reason: 'raw_only', sources: ['models'],
            operations: [], pricingParent: null, thinkingLevel: null, quotaGroup: null,
            sortOrder: null, sortLabels: [], tieredCandidates: [],
          }],
        },
        catalogFailure: {
          attemptedAt: '2026-12-02T09:00:00Z', reason: 'access_denied', httpStatus: 403,
          observationId: 'failed-sync-17', projectReference: 'c'.repeat(64), credentialRevision: 17,
        },
      }}
      catalogObservedAt={null}
      formatDate={formatDate}
    />
  )
  await expect.element(screen.getByRole('status')).toHaveTextContent(/last confirmed catalog.*HTTP 403.*09:00/)
  await expect.element(screen.getByRole('status')).toHaveTextContent('failed-sync-17')
  await expect.element(screen.getByRole('status')).toHaveTextContent('c'.repeat(64))
  await expect.element(screen.getByRole('status')).toHaveTextContent(/revision.*17/i)
  await expect.element(screen.getByText(/Model catalog last observed/)).toHaveTextContent(/08:00/)
  await screen.getByText('Account model eligibility (1)').click()
  await expect.element(screen.getByText('Discovered without selectable evidence')).toBeVisible()
  await expect.element(screen.getByText('Upstream fields')).toBeVisible()
})

test('distinguishes a first catalog failure from a confirmed empty catalog', async () => {
  const base = { planObservation: null, planRefreshFailed: false }
  const screen = await render(
    <GeminiObservation
      observation={{ ...base, catalogObservation: null, catalogFailure: {
        attemptedAt: '2026-12-02T09:00:00Z', reason: 'timeout', httpStatus: null,
      } }}
      catalogObservedAt={null}
      formatDate={formatDate}
    />
  )
  await expect.element(screen.getByRole('status')).toHaveTextContent(/first catalog sync failed/i)
  await screen.rerender(
    <GeminiObservation
      observation={{ ...base, catalogObservation: { discoveredModelIds: [], selectableModelIds: [] } }}
      catalogObservedAt='2026-12-02T09:20:00Z'
      formatDate={formatDate}
    />
  )
  expect(screen.container.querySelector('[role=status]')).toBeNull()
  await screen.getByText('Discovered models (0)').click()
  await expect.element(screen.getByText('The upstream service returned an empty list.').first()).toBeVisible()
})

test('shows a published group alias and identifies an authorized model with missing pricing', async () => {
  const screen = await render(<GroupCatalogResult result={{
    groupEnabled: true, accountInScope: true, configRevision: 83,
    rows: [
      { modelId: 'model-high', publicModelId: 'premium', groupAuthorized: true, priced: true, published: true, reason: 'published' },
      { modelId: 'other-model', publicModelId: 'other-model', groupAuthorized: true, priced: false, published: false, reason: 'missing_price' },
    ],
  }} />)
  await expect.element(screen.getByRole('row').filter({ hasText: 'premium' })).toHaveTextContent(/model-high.*premium.*Allowed.*Available.*Published/)
  await expect.element(screen.getByRole('row').filter({ hasText: 'other-model' })).toHaveTextContent(/Allowed.*Missing.*No effective price/)
  await screen.rerender(<GroupCatalogResult result={{
    groupEnabled: true, accountInScope: false, configRevision: 84, rows: [],
  }} />)
  await expect.element(screen.getByText(/excludes this account/i)).toBeVisible()
  expect(screen.container.querySelector('table')).toBeNull()
})
