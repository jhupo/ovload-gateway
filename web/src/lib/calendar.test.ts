import { expect, test } from 'vitest'
import { addCalendarDays, calendarDate, calendarDayStart } from './calendar'

test('Shanghai day boundaries include midnight and exclude the next day', () => {
  expect(calendarDate('2026-11-08T16:00:00Z', 'Asia/Shanghai')).toBe(
    '2026-11-09'
  )
  expect(
    new Date(calendarDayStart('2026-11-09', 'Asia/Shanghai')).toISOString()
  ).toBe('2026-11-08T16:00:00.000Z')
  expect(calendarDate('2026-11-09T15:59:59Z', 'Asia/Shanghai')).toBe(
    '2026-11-09'
  )
  expect(calendarDate('2026-11-09T16:00:00Z', 'Asia/Shanghai')).toBe(
    '2026-11-10'
  )
})
test('calendar ranges handle DST and month boundaries without assuming 24 hours', () => {
  const start = calendarDayStart('2026-03-08', 'America/New_York')
  const end = calendarDayStart('2026-03-09', 'America/New_York')
  expect(end - start).toBe(23 * 3600000)
  expect(
    calendarDayStart('2026-11-02', 'America/New_York') -
      calendarDayStart('2026-11-01', 'America/New_York')
  ).toBe(25 * 3600000)
  expect(addCalendarDays('2024-02-28', 1)).toBe('2024-02-29')
  expect(addCalendarDays('2026-12-31', 1)).toBe('2027-01-01')
  expect(Number.isNaN(calendarDayStart('', 'UTC'))).toBe(true)
})
