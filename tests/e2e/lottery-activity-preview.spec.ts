import { expect, test } from '../../web/node_modules/@playwright/test'
import type { LotteryState } from '../../web/src/hooks/use-engagement'
import { mockPageSettings, unavailable } from './settings-api-fixture'

test('starts a lottery with validated rules and retries the same command safely', async ({ page }) => {
  await mockPageSettings(page)
  let current: LotteryState['current'] = null
  let fail = true
  const writes: unknown[] = []
  await page.route('**/api/admin/v1/engagement/lottery', (route) => route.fulfill({ json: {
    current, winners: [], personalWinnings: [], rounds: [],
  } }))
  await page.route('**/api/admin/v1/engagement', (route) => {
    const payload: unknown = route.request().postDataJSON()
    writes.push(payload)
    if (fail) return unavailable(route)
    if (payload && typeof payload === 'object' && 'op' in payload && payload.op === 'end_lottery') {
      current = null
      return route.fulfill({ json: { id: 1 } })
    }
    current = { id: 1, rewardCents: 1250, winnerCount: 2, participantTarget: 10, minimumRechargeCents: 0, humanVerification: false, participants: 0, joined: false }
    return route.fulfill({ json: { id: 1 } })
  })
  await page.goto('/page-settings')
  await page.getByRole('tab', { name: 'Lottery', exact: true }).click()
  const start = page.getByRole('button', { name: 'Start lottery', exact: true })
  await start.click()
  const editor = page.getByRole('dialog')
  const submit = editor.getByRole('button', { name: 'Start lottery', exact: true })
  const reward = editor.getByLabel('Reward per winner ($)', { exact: true })
  await reward.fill('0')
  await submit.click()
  await expect(reward).toHaveAttribute('aria-invalid', 'true')
  expect(writes).toHaveLength(0)
  await reward.fill('12.50')
  await editor.getByLabel('Number of winners', { exact: true }).fill('2')
  await editor.getByLabel('Participants to draw', { exact: true }).fill('10')
  await editor.getByLabel('Minimum lifetime recharge (CNY)', { exact: true }).fill('0')
  await submit.click()
  await expect.poll(() => writes.length).toBe(1)
  await expect(editor).toBeVisible()
  fail = false
  await submit.click()
  await expect(editor).toBeHidden()
  expect(writes[0]).toMatchObject({
    op: 'start_lottery', key: expect.any(String), reward_cents: 1250,
    winner_count: 2, participant_target: 10,
  })
  expect(writes[1]).toEqual(writes[0])
  await expect(start).toBeDisabled()
  const end = page.getByRole('button', { name: 'End activity', exact: true })
  await expect(end).toBeEnabled()
  await end.click()
  const confirmation = page.getByRole('alertdialog', { name: 'End activity' })
  await confirmation.getByRole('button', { name: 'Cancel', exact: true }).click()
  expect(writes).toHaveLength(2)
  await end.click()
  await confirmation.getByRole('button', { name: 'Continue', exact: true }).click()
  await expect(confirmation).toBeHidden()
  expect(writes[2]).toEqual({ op: 'end_lottery', round_id: 1 })
  await expect(start).toBeEnabled()
})
