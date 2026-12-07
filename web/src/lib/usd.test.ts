import { expect, test } from 'vitest'
import { formatUsd } from './usd'

test.each([
  ['0', '$0.00'],
  ['1.2', '$1.20'],
  ['0.0014', '$0.001'],
  ['0.0015', '$0.002'],
  ['0.0004', '$0.00'],
  ['0.9995', '$1.00'],
  ['12345.995', '$12,346.00'],
])('formats %s as %s', (value, display) => {
  expect(formatUsd(value, 'en-US')).toBe(display)
})
