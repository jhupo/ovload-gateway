import { downloadBlob } from '@/lib/download'

export function downloadCsv(name: string, rows: unknown[][]) {
  const cell = (value: unknown) => {
    let text = value == null ? '' : String(value)
    if (/^[\s]*[=+@-]/.test(text)) text = "'" + text
    return '"' + text.replaceAll('"', '""') + '"'
  }
  const blob = new Blob(
    ['\uFEFF', rows.map((row) => row.map(cell).join(',')).join('\r\n')],
    { type: 'text/csv;charset=utf-8' }
  )
  downloadBlob(name, blob)
}
