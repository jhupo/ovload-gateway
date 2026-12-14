import type {
  CustomerUsageDay,
  CustomerUsageFilter,
} from '@/api/customer-usage'
import { calendarDate } from '@/lib/calendar'

export function usageTrendBuckets({
  items,
  filter,
  hourly,
  timeZone,
}: {
  items: CustomerUsageDay[]
  filter: CustomerUsageFilter
  hourly: boolean
  timeZone: string
}) {
  const step = hourly ? 3_600_000 : 86_400_000
  const from = Date.parse(filter.from)
  const to = Date.parse(filter.to)
  const start = hourly
    ? Math.floor(from / step) * step
    : Date.parse(calendarDate(from, timeZone))
  const end = hourly ? to : Date.parse(calendarDate(to - 1, timeZone)) + step
  const rows = new Map(
    items.map((row) => [
      Date.parse(hourly ? row.bucket_start : row.date),
      row.summary,
    ])
  )
  const stamps: number[] = []
  for (let stamp = start; stamp < end; stamp += step) stamps.push(stamp)
  return { stamps, rows }
}
