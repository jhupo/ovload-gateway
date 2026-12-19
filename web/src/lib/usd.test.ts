import { expect, test } from 'vitest'
import { formatBalanceUsd, formatUsd } from './usd'

test.each([
  ['0', '$0.00'],
  ['1.2', '$1.20'],
  ['0.0014', '$0.002'],
  ['0.0015', '$0.002'],
  ['0.0004', '$0.001'],
  ['0.0000000001', '$0.001'],
  ['1.2301', '$1.231'],
  ['0.9995', '$1.00'],
  ['12345.995', '$12,345.995'],
  ['12345.9991', '$12,346.00'],
])('formats %s as %s', (value, display) => {
  expect(formatUsd(value, 'en-US')).toBe(display)
})

test.each([
  ['0', '$0'],
  ['0.0099999999', '$0'],
  ['12', '$12'],
  ['12.3000000000', '$12.3'],
  ['12.50', '$12.5'],
  ['12.05', '$12.05'],
  ['12.3490000000', '$12.34'],
  ['9999999999.9999999999', '$9,999,999,999.99'],
  [null, '\u2014'],
  [undefined, '\u2014'],
  ['not a balance', '\u2014'],
])('formats balance %s as %s', (value, display) => {
  expect(formatBalanceUsd(value, 'en-US')).toBe(display)
})

test('uses the locale grouping and decimal separator for balances', () => {
  expect(formatBalanceUsd('12345.067', 'de-DE')).toBe('$12.345,06')
})
