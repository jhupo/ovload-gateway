/** Parses a nonnegative numeric(20, 10) USD amount into scale-10 integer units. */
export function parseUsd(value: string): bigint | null {
  if (!/^\d{1,10}(?:\.\d{1,10})?$/.test(value)) return null
  const [integer, fraction = ''] = value.split('.')
  return BigInt(integer) * 10_000_000_000n + BigInt(fraction.padEnd(10, '0'))
}

/** Formats exact backend USD decimals without a floating-point conversion. */
export function formatUsd(value: string | null | undefined, locale: string) {
  if (value == null || !/^\d+(?:\.\d{1,10})?$/.test(value)) return '\u2014'
  const [integer, fraction = ''] = value.split('.')
  const displayScale = 1_000n
  const roundingUnit = 10_000_000n
  const scaled = BigInt(integer) * 10_000_000_000n + BigInt(fraction.padEnd(10, '0'))
  const rounded = (scaled + roundingUnit - 1n) / roundingUnit
  const whole = new Intl.NumberFormat(locale).format(rounded / displayScale)
  const separator =
    new Intl.NumberFormat(locale)
      .formatToParts(1.1)
      .find((part) => part.type === 'decimal')?.value ?? '.'
  const decimals = (rounded % displayScale)
    .toString()
    .padStart(3, '0')
    .replace(/0$/, '')
  return `$${whole}${separator}${decimals}`
}

/** Truncates a USD balance to cents before formatting it for display. */
export function formatBalanceUsd(value: string | null | undefined, locale: string): string {
  if (value == null || !/^\d+(?:\.\d{1,10})?$/.test(value)) return '\u2014'
  const [integer, fraction = ''] = value.split('.')
  const formatter = new Intl.NumberFormat(locale)
  const whole = formatter.format(BigInt(integer))
  const cents = fraction.slice(0, 2).replace(/0+$/, '')
  if (!cents) return `$${whole}`
  const separator = formatter.formatToParts(1.1).find((part) => part.type === 'decimal')?.value
  const decimals = new Intl.NumberFormat(locale, { minimumIntegerDigits: cents.length }).format(Number(cents))
  return `$${whole}${separator ?? '.'}${decimals}`
}
