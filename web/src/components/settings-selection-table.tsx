import { useCallback, useId, useMemo, useRef, useState } from 'react'
import {
  type ColumnDef,
  flexRender,
  getCoreRowModel,
  getFilteredRowModel,
  getSortedRowModel,
  useReactTable,
} from '@tanstack/react-table'
import { Plus, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { ConfigurationSection } from '@/components/configuration-section'
import { DataTableRows } from '@/components/data-table/rows'
import { TableViewport } from '@/components/data-table/viewport'
import { FieldError } from '@/components/field-layout'
import {
  DataTableColumnHeader,
  DataTableToolbar,
} from '@/components/data-table'

type SelectionOption = {
  id: string
  name: string
  detail: string
  status?: string
  visibility?: string
  accountCount?: number
  rate?: string
}

export function SettingsSelectionTable({
  title,
  addLabel,
  selectLabel,
  detailLabel,
  options,
  selected,
  onChange,
  testId,
  filterDetail = false,
  rateLabel,
  error,
  fieldName,
}: {
  title: string
  addLabel: string
  selectLabel: string
  detailLabel: string
  options: SelectionOption[]
  selected: string[]
  onChange: (ids: string[]) => void
  testId: string
  filterDetail?: boolean
  rateLabel?: string
  error?: string
  fieldName?: string
}) {
  const { t } = useTranslation()
  const tr = useCallback((key: string) => t('settingsSelection.' + key), [t])
  const id = useId()
  const [open, setOpen] = useState(false)
  const [choice, setChoice] = useState('')
  const [removing, setRemoving] = useState<SelectionOption | null>(null)
  const addRef = useRef<HTMLButtonElement>(null)
  const tableRef = useRef<HTMLDivElement>(null)
  const removeTrigger = useRef<HTMLButtonElement | null>(null)
  const available = options.filter((item) => !selected.includes(item.id))
  const rows = useMemo(
    () =>
      selected.map(
        (id) =>
          options.find((item) => item.id === id) ?? {
            id,
            name: id,
            detail: '-',
          }
      ),
    [options, selected]
  )
  const columns = useMemo<ColumnDef<SelectionOption>[]>(
    () => [
      {
        accessorKey: 'name',
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={tr('name')} />
        ),
        cell: ({ row }) => (
          <span
            className='block truncate font-medium'
            title={row.original.name}
          >
            {row.original.name}
          </span>
        ),
        meta: { label: tr('name'), thClassName: filterDetail ? 'w-[28%]' : 'w-[42%]' },
        enableHiding: false,
      },
      {
        accessorKey: 'detail',
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={detailLabel} />
        ),
        meta: { label: detailLabel, thClassName: filterDetail ? 'w-[22%]' : undefined },
        filterFn: (row, key, values: string[]) =>
          values.includes(row.getValue(key)),
      },
      ...(rateLabel
        ? [
            {
              accessorKey: 'rate',
              header: ({ column }) => (
                <DataTableColumnHeader column={column} title={rateLabel} />
              ),
              cell: ({ row }) => (
                <span className='tabular-nums'>{row.original.rate}</span>
              ),
              meta: { label: rateLabel },
            } satisfies ColumnDef<SelectionOption>,
          ]
        : []),
      ...(filterDetail
        ? [
            {
              accessorKey: 'visibility',
              header: ({ column }) => (
                <DataTableColumnHeader
                  column={column}
                  title={t('groups.type')}
                />
              ),
              cell: ({ row }) => row.original.visibility,
              meta: { label: t('groups.type') },
            } satisfies ColumnDef<SelectionOption>,
            {
              accessorKey: 'status',
              header: ({ column }) => (
                <DataTableColumnHeader
                  column={column}
                  title={t('groups.status')}
                />
              ),
              cell: ({ row }) => (
                <Badge variant='outline'>{row.original.status}</Badge>
              ),
              meta: { label: t('groups.status') },
            } satisfies ColumnDef<SelectionOption>,
          ]
        : []),
      ...(filterDetail
        ? [
            {
              accessorKey: 'accountCount',
              header: ({ column }) => (
                <DataTableColumnHeader
                  column={column}
                  title={t('groups.accounts')}
                  className='justify-start'
                />
              ),
              cell: ({ row }) => (
                <span className='block text-left tabular-nums'>
                  {row.original.accountCount}
                </span>
              ),
              meta: { label: t('groups.accounts') },
            } satisfies ColumnDef<SelectionOption>,
          ]
        : []),
      {
        id: 'actions',
        meta: { rowActions: true },
        header: () => <span className='sr-only'>{t('groups.actions')}</span>,
        enableSorting: false,
        enableHiding: false,
        cell: ({ row }) => (
          <div className='text-end'>
            <Button
              type='button'
              size='icon'
              variant='ghost'
              className='size-11 md:size-8'
              aria-label={t('settingsSelection.remove', {
                name: row.original.name,
              })}
              onClick={(event) => {
                removeTrigger.current = event.currentTarget
                setRemoving(row.original)
              }}
            >
              <Trash2 aria-hidden='true' className='size-4' />
            </Button>
          </div>
        ),
      },
    ],
    [detailLabel, filterDetail, rateLabel, t, tr]
  )
  // TanStack Table owns mutable state and cannot be compiler-memoized.
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: rows,
    columns,
    getRowId: (row) => row.id,
    getCoreRowModel: getCoreRowModel(),
    getFilteredRowModel: getFilteredRowModel(),
    getSortedRowModel: getSortedRowModel(),
  })
  const changeOpen = (next: boolean) => {
    if (!next && choice) {
      toast.warning(tr('unsavedSelection'), {
        id: 'settings-selection-dirty',
      })
      return
    }
    setOpen(next)
    setChoice('')
  }
  return (
    <section data-testid={testId} className='min-w-0 space-y-4'>
      <ConfigurationSection title={title}>
        <div className='space-y-4'>
          <DataTableToolbar
            actions={
              <Dialog open={open} onOpenChange={changeOpen}>
                <DialogTrigger asChild>
                  <Button
                    ref={addRef}
                    type='button'
                    variant='outline'
                    size='sm'
                    className='h-8'
                    disabled={!available.length}
                  >
                    <Plus aria-hidden='true' className='size-4' />
                    {addLabel}
                  </Button>
                </DialogTrigger>
                <DialogContent
                  onCloseAutoFocus={(event) => {
                    if (addRef.current?.disabled) {
                      event.preventDefault()
                      tableRef.current?.focus()
                    }
                  }}
                >
                  <DialogHeader>
                    <DialogTitle>{addLabel}</DialogTitle>
                    <DialogDescription className='sr-only'>
                      {selectLabel}
                    </DialogDescription>
                  </DialogHeader>
                  <div className='space-y-2'>
                    <Label htmlFor={id + '-choice'}>{selectLabel}</Label>
                    <Select value={choice} onValueChange={setChoice}>
                      <SelectTrigger
                        id={id + '-choice'}
                        className='w-full min-w-0'
                      >
                        <SelectValue placeholder={selectLabel} />
                      </SelectTrigger>
                      <SelectContent>
                        {available.map((item) => (
                          <SelectItem key={item.id} value={item.id}>
                            {item.name}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>
                  <DialogFooter>
                    <Button
                      type='button'
                      variant='outline'
                      onClick={() => {
                        setChoice('')
                        setOpen(false)
                      }}
                    >
                      {t('common.cancel')}
                    </Button>
                    <Button
                      type='button'
                      disabled={!available.some((item) => item.id === choice)}
                      onClick={() => {
                        if (!available.some((item) => item.id === choice))
                          return
                        onChange([...selected, choice])
                        setChoice('')
                        setOpen(false)
                      }}
                    >
                      {tr('apply')}
                    </Button>
                  </DialogFooter>
                </DialogContent>
              </Dialog>
            }
            table={table}
            searchKey='name'
            searchPlaceholder={t('settingsSelection.search', {
              name: title,
            })}
            filters={
              filterDetail
                ? [
                    {
                      columnId: 'detail',
                      title: detailLabel,
                      options: [
                        ...new Set(options.map((item) => item.detail)),
                      ].map((detail) => ({ value: detail, label: detail })),
                    },
                  ]
                : []
            }
          />
          <TableViewport
            ref={tableRef}
            className='max-h-80 aria-invalid:border-destructive'
            role='group'
            aria-label={title}
            tabIndex={-1}
            aria-invalid={!!error}
            aria-describedby={error ? id + '-error' : undefined}
            data-audit-field={fieldName}
          >
            <ul className='divide-y md:hidden'>
              {table.getRowModel().rows.map((row) => (
                <li key={row.id} className='flex min-w-0 items-center gap-2 p-3'>
                  <dl className='grid min-w-0 flex-1 gap-1 text-sm'>
                    {row.getVisibleCells().filter((cell) => cell.column.id !== 'actions').map((cell) => (
                      <div key={cell.id} className='flex min-w-0 flex-wrap items-baseline gap-x-2 wrap-anywhere'>
                        <dt className={cell.column.id === 'name' ? 'sr-only' : 'text-muted-foreground'}>
                          {cell.column.columnDef.meta?.label}
                        </dt>
                        <dd className='min-w-0'>
                          {flexRender(cell.column.columnDef.cell, cell.getContext())}
                        </dd>
                      </div>
                    ))}
                  </dl>
                  {row.getVisibleCells().filter((cell) => cell.column.id === 'actions').map((cell) => (
                    <div key={cell.id} className='shrink-0'>
                      {flexRender(cell.column.columnDef.cell, cell.getContext())}
                    </div>
                  ))}
                </li>
              ))}
              {!table.getRowModel().rows.length && (
                <li className='p-4 text-sm text-muted-foreground'>
                  {selected.length ? t('common.no_data') : tr('empty')}
                </li>
              )}
            </ul>
            <DataTableRows
              table={table}
              label={title}
              stickyHeader
              containerClassName='hidden md:block'
              className={
                filterDetail
                  ? 'min-w-[720px] table-fixed'
                  : 'min-w-[520px] table-fixed'
              }
              empty={
                <p className='grid h-24 place-items-center text-muted-foreground'>
                  {selected.length ? t('common.no_data') : tr('empty')}
                </p>
              }
            />
          </TableViewport>
        </div>
        {error && (
          <FieldError id={id + '-error'}>{error}</FieldError>
        )}
      </ConfigurationSection>
      <AlertDialog
        open={!!removing}
        onOpenChange={(next) => {
          if (!next) setRemoving(null)
        }}
      >
        <AlertDialogContent
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            const target = removeTrigger.current?.isConnected
              ? removeTrigger.current
              : addRef.current
            target?.focus()
          }}
        >
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t('settingsSelection.removeConfirm', {
                name: removing?.name,
              })}
            </AlertDialogTitle>
            <AlertDialogDescription className='sr-only'>
              {title}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <Button
              type='button'
              variant='destructive'
              onClick={() => {
                if (!removing) return
                onChange(selected.filter((item) => item !== removing.id))
                removeTrigger.current = null
                setRemoving(null)
              }}
            >
              {tr('removeAction')}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  )
}
