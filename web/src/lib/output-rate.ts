export function formatOutputRate({
  outputTokens,
  firstTokenMs,
  totalMs,
  locale,
}: {
  outputTokens: number | null
  firstTokenMs: number | null
  totalMs: number | null
  locale: string
}) {
  if (
    outputTokens == null ||
    outputTokens <= 0 ||
    firstTokenMs == null ||
    totalMs == null ||
    totalMs <= firstTokenMs
  ) {
    return null
  }

  const rate = (outputTokens * 1000) / (totalMs - firstTokenMs)
  const formatted = new Intl.NumberFormat(locale, {
    maximumFractionDigits: 1,
  }).format(rate)
  return `${formatted} t/s`
}
