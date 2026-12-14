import { useTranslation } from 'react-i18next'
import { formatUsd } from '@/lib/usd'

export function useAccountFormat() {
  const { t, i18n } = useTranslation()
  const unknown = t('upstreamAccounts.unknown')
  return {
    unknown,
    number: (value: number | null | undefined) =>
      value == null
        ? unknown
        : new Intl.NumberFormat(i18n.language).format(value),
    percent: (value: number | null | undefined) =>
      value == null
        ? unknown
        : `${new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 1 }).format(value)}%`,
    money: (value: string | null | undefined) =>
      value == null ? unknown : formatUsd(value, i18n.language),
    date: (value: string | null | undefined) => {
      if (!value) return unknown
      const parsed = new Date(value)
      return Number.isNaN(parsed.valueOf())
        ? unknown
        : new Intl.DateTimeFormat(i18n.language, {
            dateStyle: 'medium',
            timeStyle: 'short',
          }).format(parsed)
    },
  }
}
