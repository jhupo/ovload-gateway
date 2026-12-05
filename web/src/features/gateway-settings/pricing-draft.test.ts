import { expect, test } from 'vitest'
import { pricingProviderOptions } from '@/lib/upstream-platforms'
import type {
  ProcurementCatalog,
  ProcurementPrice,
} from '@/api/procurement-pricing'
import {
  canonicalPrice,
  emptyPrices,
  newPricingEntry,
  normalizedPrice,
  pricingErrors,
  pricingRows,
  priceEditorEntry,
} from './pricing-draft'

const price = (input = '1.2500'): ProcurementPrice => ({
  multiplierBps: 10_000,
  bands: {
    standard: { input, output: '10', cacheRead: '0.0001', cacheWrite: '0' },
  },
})
const entry = (provider = 'openai') => ({
  ...newPricingEntry(provider),
  model: 'fixture-model',
  bands: price().bands,
})

test('USD per million retains exact per-token precision and rejects rounding', () => {
  expect(canonicalPrice('0001.2500')).toBe('1.25')
  expect(canonicalPrice('0.0001')).toBe('0.0001')
  expect(canonicalPrice('1000000.0000')).toBe('1000000')
  expect(canonicalPrice('0')).toBe('0')
  for (const value of [
    '',
    '-1',
    '+1',
    '1e3',
    '0.00001',
    '1000000.0001',
    '1000001',
    'NaN',
  ])
    expect(canonicalPrice(value)).toBeNull()
  expect(normalizedPrice(entry())).toEqual({
    ...price(),
    bands: {
      standard: {
        input: '1.25',
        output: '10',
        cacheRead: '0.0001',
        cacheWrite: '0',
      },
    },
  })
})

test('four provider families use the same token price fields', () => {
  expect(
    pricingProviderOptions([
      'openai_api',
      'xai_api',
      'xai',
      'gemini',
      'openai',
      'claude',
    ])
  ).toEqual([
    { value: 'openai', label: 'OpenAI' },
    { value: 'claude', label: 'Claude' },
    { value: 'gemini', label: 'Gemini' },
    { value: 'xai', label: 'xAI' },
  ])
  for (const provider of ['openai', 'claude', 'gemini', 'xai']) {
    expect(pricingErrors(entry(provider), false)).toEqual({})
    const empty = { ...entry(provider), bands: { standard: emptyPrices() } }
    expect(pricingErrors(empty, false)['bands.standard.input']).toBeTruthy()
    expect(pricingErrors(empty, true)).toEqual({})
    expect(normalizedPrice(empty).bands).toEqual({})
  }
  expect(pricingErrors({ ...entry(), multiplierBps: 0 }, false)).toEqual({})
  expect(
    pricingErrors({ ...entry(), multiplierBps: 1_000_001 }, false)
  ).toHaveProperty('multiplierBps')
})

test('catalog projection shows four providers and preserves sparse overrides', () => {
  const storedBands = { fast: price('6').bands.standard }
  const legacySync = { multiplierBps: 10_000, bands: { standard: undefined, ...storedBands } }
  const catalog: ProcurementCatalog = {
    defaults: {
      openai: { 'fixture-model': price('4') },
      claude: { 'claude-model': price('0') },
      gemini: { 'gemini-model': price() },
      xai: { 'grok-model': price() },
      openai_api: { 'legacy-row': price() },
      xai_api: { 'legacy-row': price() },
    },
    synced: {
      openai: {
        'fixture-model': {
          ...legacySync,
        },
      },
    },
    overrides: {
      openai: { 'fixture-model': { multiplierBps: 12_500, bands: {} } },
    },
    syncedAt: null,
    syncedAtDisplay: null,
  }
  const rows = pricingRows(catalog)
  expect(rows.map((row) => row.provider)).toEqual([
    'claude',
    'gemini',
    'openai',
    'xai',
  ])
  expect(rows[0].effective.bands.standard?.input).toBe('0')
  expect(rows[0].knownModel).toBe(true)
  const openai = rows.find((row) => row.provider === 'openai')!
  expect(openai.bands).toEqual({})
  expect(openai.effective.bands.standard?.input).toBe('4')
  expect(Object.keys(openai.effective.bands)).toEqual(['standard'])
  expect(openai.effective.multiplierBps).toBe(12_500)
  expect(openai.source).toBe('override')
  expect(normalizedPrice(openai)).toEqual({ multiplierBps: 12_500, bands: {} })
  const editor = priceEditorEntry(openai)
  expect(editor.multiplierBps).toBe(10_000)
  expect(editor.bands.standard?.input).toBe('4')
  expect(Object.keys(editor.bands)).toEqual(['standard'])
  editor.bands.standard!.input = '7'
  expect(openai.effective.bands.standard?.input).toBe('4')
})

test('model IDs retain case and follow the backend UTF-8 byte and whitespace limits', () => {
  expect(pricingErrors({ ...entry(), model: 'Fixture-model' }, false)).toEqual(
    {}
  )
  expect(
    pricingErrors({ ...entry(), model: '\u6a21'.repeat(42) }, false)
  ).toEqual({})
  for (const model of [
    '',
    ' fixture-model',
    'fixture model',
    'fixture\u0001model',
    'x'.repeat(129),
    '\u6a21'.repeat(43),
  ])
    expect(pricingErrors({ ...entry(), model }, false)).not.toEqual({})
})

test('deleted prices mask built-in and synced rows while preserving other providers', () => {
  const catalog: ProcurementCatalog = {
    defaults: {
      openai: { 'fixture-model': price() },
      xai: { 'fixture-model': price() },
    },
    synced: { openai: { 'fixture-model': price('2') } },
    overrides: {
      openai: {
        'fixture-model': { deleted: true, multiplierBps: 10000, bands: {} },
      },
    },
    syncedAt: null,
    syncedAtDisplay: null,
  }
  expect(pricingRows(catalog).map((row) => row.provider)).toEqual(['xai'])
  catalog.overrides.openai['fixture-model'] = price('3')
  expect(
    pricingRows(catalog).find((row) => row.provider === 'openai')?.effective
      .bands.standard?.input
  ).toBe('3')
})

test('OpenAI operation fees preserve zero, precision, inheritance and removal of an override', () => {
  const catalog: ProcurementCatalog = {
    defaults: { openai: { sample: { ...price(), searchCallUsd: '1' } } },
    synced: { openai: { sample: { ...price(), realtimeSessionUsd: '0.1250' } } },
    overrides: { openai: { sample: { ...price(), searchCallUsd: '0' } } },
    syncedAt: null,
    syncedAtDisplay: null,
  }
  const editor = priceEditorEntry(pricingRows(catalog)[0])
  expect(normalizedPrice(editor)).toMatchObject({ searchCallUsd: '0', realtimeSessionUsd: '0.125' })
  expect(normalizedPrice({ ...editor, searchCallUsd: undefined })).not.toHaveProperty('searchCallUsd')
  expect(pricingErrors({ ...editor, searchCallUsd: '0.00000000001' }, true)).toHaveProperty('searchCallUsd')
  expect(pricingErrors({ ...editor, provider: 'openai_api' }, true)).toHaveProperty('provider')
  delete catalog.overrides.openai.sample
  expect(priceEditorEntry(pricingRows(catalog)[0]).searchCallUsd).toBe('1')
})

test('operation-only OpenAI models accept decimal(20,10) fees and omit empty token rates', () => {
  for (const key of ['searchCallUsd', 'realtimeSessionUsd'] as const) {
    const draft = { ...entry('openai'), bands: { standard: emptyPrices() }, [key]: '0.0000000001' }
    expect(pricingErrors(draft, false)).toEqual({})
    expect(normalizedPrice(draft)).toEqual({ multiplierBps: 10_000, bands: {}, [key]: '0.0000000001' })
    expect(pricingErrors({ ...draft, [key]: '9999999999.9999999999' }, false)).toEqual({})
    expect(pricingErrors({ ...draft, [key]: '9999999999.9999999999', multiplierBps: 20_000 }, false)).toHaveProperty(key)
    expect(pricingErrors({ ...draft, [key]: '10000000000' }, false)).toHaveProperty(key)
    expect(pricingErrors({ ...draft, [key]: '0' }, false)).toEqual({})
    expect(pricingErrors({ ...draft, bands: { standard: { ...emptyPrices(), input: '5' } } }, false)).not.toEqual({})
  }
})

test('submitted pricing rejects obsolete bands for each provider', () => {
  const standard = price().bands.standard
  for (const provider of ['openai', 'claude', 'gemini', 'xai']) {
    for (const band of ['fast', 'ultrafast', 'flex', 'long_standard', 'image']) {
      const draft = { ...entry(provider), bands: { standard, [band]: standard } }
      expect(pricingErrors(draft, true)).toHaveProperty('bands', 'invalid')
    }
  }
})
