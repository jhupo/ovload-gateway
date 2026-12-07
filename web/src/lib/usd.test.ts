import { expect, test } from 'vitest'
import { formatUsd } from './usd'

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
