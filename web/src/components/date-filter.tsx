import { useState } from 'react'
import { format } from 'date-fns'
import { CalendarDays } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover'
import { MonthAndYearCalendar } from '@/components/shadcn-space/calendar/calendar-05'

export function DateFilter({
  value,
  onChange,
  label,
}: {
  value: string
  onChange: (v: string) => void
  label: string
}) {
  const [open, setOpen] = useState(false)
  const selected = value ? new Date(value + 'T12:00:00') : undefined
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant='outline'
          className='h-8 min-w-0 justify-between font-normal'
          aria-label={label}
        >
          {value || label}
          <CalendarDays className='size-4' />
        </Button>
      </PopoverTrigger>
      <PopoverContent align='start' className='w-auto p-0'>
        <MonthAndYearCalendar
          mode='single'
          selected={selected}
          defaultMonth={selected}
          startMonth={new Date(2020, 0)}
          endMonth={new Date(2100, 11)}
          onSelect={(d) => {
            onChange(d ? format(d, 'yyyy-MM-dd') : '')
            setOpen(false)
          }}
        />
      </PopoverContent>
    </Popover>
  )
}
