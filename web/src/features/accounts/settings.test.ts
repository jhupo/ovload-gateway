import { expect, test } from 'vitest'
import { accountChanges, defaultSettings, invalidSettings } from './settings'

test('only sends changed OS and schedule fields, including explicit resets', () => {
  const initial = {
    ...defaultSettings,
    clientOsPersona: { mode: 'auto', os: 'linux' } as const,
    qualityScheduleOverride: true,
  }
  expect(accountChanges(initial, { ...initial, weight: 2 })).toEqual({
    ...defaultSettings,
    weight: 2,
  })
  const unlocked = { ...initial, clientOsPersona: { mode: 'auto' } as const }
  expect(accountChanges(unlocked, { ...unlocked, notes: 'edited' })).toEqual({
    ...defaultSettings,
    notes: 'edited',
  })
  for (const qualityScheduleOverride of [null, false]) {
    const changes = { ...defaultSettings, clientOsPersona: { mode: 'auto' } as const, qualityScheduleOverride }
    expect(accountChanges(initial, changes)).toEqual(changes)
  }
})

test('new accounts start enabled and may be disabled explicitly', () => {
  expect(defaultSettings.enabled).toBe(true)
  expect(invalidSettings(defaultSettings)).toBeNull()
  expect(invalidSettings({ ...defaultSettings, enabled: false })).toBeNull()
})
