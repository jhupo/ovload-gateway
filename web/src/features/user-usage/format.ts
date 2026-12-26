import { useTranslation } from 'react-i18next'
import type { CustomerUsageRecord } from '@/api/customer-usage'
import { formatOutputRate } from '@/lib/output-rate'
import { formatUsd } from '@/lib/usd'
import { useSiteTimezone } from '@/hooks/use-site-timezone'

export function useUsageFormat() {
  const { i18n, t } = useTranslation()
  const timeZone = useSiteTimezone()
  const number = new Intl.NumberFormat(i18n.language)
  const seconds = new Intl.NumberFormat(i18n.language, {
    maximumFractionDigits: 2,
  })
  const date = new Intl.DateTimeFormat(i18n.language, {
    timeZone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hourCycle: 'h23',
  })
  const compact = new Intl.NumberFormat('en', {
    notation: 'compact',
    maximumFractionDigits: 1,
  })
  return {
    compact: (value: number | null | undefined) =>
      value == null ? '—' : compact.format(value),
    number: (value: number | null | undefined) =>
      value == null ? '\u2014' : number.format(value),
    outputRate: (record: CustomerUsageRecord) =>
      formatOutputRate({
        outputTokens: record.output_tokens,
        firstTokenMs: record.first_token_ms,
        totalMs: record.latency_ms,
        locale: i18n.language,
      }),
    money: (value: string | null | undefined) =>
      formatUsd(value, i18n.language),
    billingLabel: () => t('usage.billing'),
    funding: (value: string) =>
      t('usage.fundingSources.' + value, { defaultValue: value }),
    date: (value: string) => date.format(new Date(value)),
    duration: (value: number | null | undefined) =>
      value == null
        ? '\u2014'
        : value < 1000
          ? `${number.format(value)} ms`
          : `${seconds.format(value / 1000)} s`,
  }
}
