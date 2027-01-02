import { expect, test } from 'vitest'
import {
  accountChanges,
  apiRetryDraft,
  defaultApiRetryPolicy,
  defaultSettings,
  invalidApiRetryDraft,
  invalidSettings,
  parseHttpStatusCodes,
  toApiRetryPolicy,
} from './settings'

test('only sends changed OS and API retry policy fields, including explicit resets', () => {
  const initial = {
    ...defaultSettings,
    clientOsPersona: { mode: 'auto', os: 'linux' } as const,
    apiRetryPolicy: defaultApiRetryPolicy(),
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
  const updatedPolicy = {
    ...defaultApiRetryPolicy(),
    poolMode: true,
    sameAccountMaxRetries: 5,
    sameAccountRetryStatuses: [401, 429],
  }
  const changes = {
    ...defaultSettings,
    clientOsPersona: { mode: 'auto' } as const,
    apiRetryPolicy: updatedPolicy,
  }
  expect(accountChanges(initial, changes)).toEqual(changes)
})

test('validates and normalizes API retry policy drafts', () => {
  const draft = apiRetryDraft()
  expect(invalidApiRetryDraft(draft)).toBeNull()
  expect(toApiRetryPolicy(draft)).toEqual(defaultApiRetryPolicy())

  draft.poolMode = true
  draft.sameAccountMaxRetries = '0'
  draft.sameAccountRetryStatuses = '429, 401，429'
  draft.customErrorCodesEnabled = true
  draft.customErrorCodes = '503, 403'
  expect(invalidApiRetryDraft(draft)).toBeNull()
  expect(toApiRetryPolicy(draft)).toEqual({
    poolMode: true,
    sameAccountMaxRetries: 0,
    sameAccountRetryStatuses: [401, 429],
    customErrorCodesEnabled: true,
    customErrorCodes: [403, 503],
  })

  expect(invalidApiRetryDraft({ ...draft, sameAccountMaxRetries: '11' })).toBe(
    'sameAccountMaxRetries'
  )
  expect(invalidApiRetryDraft({ ...draft, sameAccountMaxRetries: '-1' })).toBe(
    'sameAccountMaxRetries'
  )
  expect(
    invalidApiRetryDraft({ ...draft, sameAccountRetryStatuses: '99' })
  ).toBe('sameAccountRetryStatuses')
  expect(invalidApiRetryDraft({ ...draft, customErrorCodes: '600' })).toBe(
    'customErrorCodes'
  )
  expect(parseHttpStatusCodes('401,')).toBeNull()
})

test('new accounts start enabled and may be disabled explicitly', () => {
  expect(defaultSettings.enabled).toBe(true)
  expect(invalidSettings(defaultSettings)).toBeNull()
  expect(invalidSettings({ ...defaultSettings, enabled: false })).toBeNull()
})
