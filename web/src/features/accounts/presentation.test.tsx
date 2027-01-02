import { expect, test, vi } from 'vitest'
import { render } from 'vitest-browser-react'
import { userEvent } from 'vitest/browser'
import type { UpstreamAccount } from '@/api/upstream-accounts'
import { AccountQuotaCell, AccountStatus, QuotaWindows } from './presentation'

vi.mock('@/hooks/use-site-timezone', () => ({ useSiteTimezone: () => 'UTC' }))

// The server returns both windows as shortTerm; duration establishes their order.
const quota: UpstreamAccount['quota'] = {
  limitReached: false,
  rateLimitedUntil: null,
  rateLimitRecoveryDisplay: null,
  rateLimitReason: null,
  recoveryProbeRequired: false,
  refreshedAt: '2026-11-18T15:00:00Z',
  refreshedAtRelative: null,
  credits: null,
  windows: [
    {
      key: 'weekly',
      group: 'shortTerm',
      windowSeconds: 604_800,
      labelDisplay: 'Weekly quota',
      usedPercent: 31,
      resetAtDisplay: '2026-11-21 22:39:39',
    },
    {
      key: 'five-hour',
      group: 'shortTerm',
      windowSeconds: 18_000,
      labelDisplay: 'Five-hour quota',
      usedPercent: 100,
      resetAtDisplay: '2026-11-19 01:31:36',
    },
  ],
}

test('account status renders status badge without per-account quality badge', async () => {
  const account = {
    quota,
    status: 'normal',
    errorReason: null,
    errorMessage: null,
  } as UpstreamAccount
  const screen = await render(<AccountStatus account={account} />)
  expect(screen.container.querySelector('button')).toBeNull()
})

test('renders both real quota percentages and reset times in the usage detail', async () => {
  const screen = await render(<QuotaWindows account={{ quota }} columns />)
  await expect
    .element(screen.getByRole('progressbar', { name: /Five-hour quota/ }))
    .toHaveAttribute('aria-valuenow', '100')
  await expect
    .element(screen.getByRole('progressbar', { name: /Weekly quota/ }))
    .toHaveAttribute('aria-valuenow', '31')
  await expect.element(screen.getByText('100%', { exact: true })).toBeVisible()
  await expect.element(screen.getByText('31%', { exact: true })).toBeVisible()
  await expect.element(screen.getByText('2026-11-19 01:31:36')).toBeVisible()
  await expect.element(screen.getByText('2026-11-21 22:39:39')).toBeVisible()
  const progress = screen.container.querySelectorAll('[role=progressbar]')
  expect(progress[0].getAttribute('aria-label')).toContain('Five-hour quota')
  expect(progress[1].getAttribute('aria-label')).toContain('Weekly quota')
})

test('keeps extra reported quota windows in the table summary popover', async () => {
  const screen = await render(
    <AccountQuotaCell
      account={{
        authenticationKind: 'oauth',
        quota: {
          ...quota,
          windows: [
            ...quota.windows,
            {
              key: 'monthly',
              windowSeconds: 2_592_000,
              labelDisplay: 'Monthly quota',
              usedPercent: 18,
              resetAtDisplay: '2026-12-21 22:39:39',
            },
          ],
        },
      }}
    />
  )
  const summary = screen.getByRole('button', { name: /shared quota/i })
  await expect.element(screen.getByText('100%', { exact: true })).toBeVisible()
  await expect.element(summary).toHaveAttribute('aria-expanded', 'false')
  expect(screen.container.querySelectorAll('[role=progressbar]')).toHaveLength(2)

  await userEvent.click(summary)

  const details = screen.getByRole('dialog')
  await expect.element(summary).toHaveAttribute('aria-expanded', 'true')
  await expect.element(details.getByText('5H', { exact: true })).toBeVisible()
  await expect.element(details.getByText('7D', { exact: true })).toBeVisible()
  await expect
    .element(details.getByRole('progressbar', { name: /Five-hour quota/ }))
    .toHaveAttribute('aria-valuenow', '100')
  await expect
    .element(details.getByRole('progressbar', { name: /Weekly quota/ }))
    .toHaveAttribute('aria-valuenow', '31')
  await expect
    .element(details.getByRole('progressbar', { name: /Monthly quota/ }))
    .toHaveAttribute('aria-valuenow', '18')
  await expect
    .element(details.getByText('2026-11-19 01:31:36'))
    .toBeVisible()
  await expect
    .element(details.getByText('2026-11-21 22:39:39'))
    .toBeVisible()
  await expect
    .element(details.getByText('One-day quota', { exact: true }))
    .not.toBeInTheDocument()
})

test('keeps unavailable usage indeterminate rather than claiming zero percent', async () => {
  const screen = await render(
    <QuotaWindows
      account={{
        quota: {
          ...quota,
          windows: [{ ...quota.windows[0], usedPercent: null }],
        },
      }}
    />
  )
  await expect
    .element(screen.getByRole('progressbar', { name: /Weekly quota/ }))
    .not.toHaveAttribute('aria-valuenow')
  await expect
    .element(screen.getByRole('progressbar', { name: /Weekly quota/ }))
    .toHaveAttribute('aria-valuetext', 'Unknown')
  expect(screen.container.textContent).not.toContain('0%')
})

test('summarizes the reported Gemini pool names and keeps the actual window duration', async () => {
  const screen = await render(
    <AccountQuotaCell account={{
      authenticationKind: 'oauth',
      provider: 'gemini',
      quota: {
        ...quota,
        windows: [
          { ...quota.windows[1], key: 'summary/neon/5h', limitId: 'neon', labelDisplay: 'Neon' },
          { ...quota.windows[0], key: 'summary/orbit/weekly', limitId: 'orbit', labelDisplay: 'Orbit' },
        ],
      },
    }} />
  )
  const summary = screen.getByRole('button', { name: 'Neon, Orbit' })
  await expect.element(summary.getByText('+Orbit')).toBeVisible()
  await userEvent.click(summary)
  const details = screen.getByRole('dialog')
  await expect.element(details.getByRole('progressbar', { name: /Orbit/ })).toHaveAttribute('aria-valuenow', '31')
  await expect.element(details.getByText('7D', { exact: true })).toBeVisible()
})
