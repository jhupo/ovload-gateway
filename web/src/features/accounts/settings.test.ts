import { expect, test } from 'vitest'
import { defaultSettings, invalidSettings } from './settings'

test('new accounts start enabled and may be disabled explicitly', () => {
  expect(defaultSettings.enabled).toBe(true)
  expect(invalidSettings(defaultSettings)).toBeNull()
  expect(invalidSettings({ ...defaultSettings, enabled: false })).toBeNull()
})
