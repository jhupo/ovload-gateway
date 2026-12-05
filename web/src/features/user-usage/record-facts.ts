import type { CustomerUsageRecord } from '@/api/customer-usage'

export function outputRate(row: CustomerUsageRecord) {
  const { output_tokens, first_token_ms, latency_ms } = row
  if (
    output_tokens == null ||
    first_token_ms == null ||
    latency_ms == null ||
    latency_ms <= first_token_ms
  )
    return '—'
  return (
    ((output_tokens * 1000) / (latency_ms - first_token_ms)).toFixed(1) + ' t/s'
  )
}
