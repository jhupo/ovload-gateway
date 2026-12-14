import type { LegalLocale } from '@/api/legal'

export function formatLegalDate(value: string, locale: LegalLocale) {
  return new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeZone: 'UTC' }).format(new Date(value))
}
