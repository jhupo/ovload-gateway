import type { LegalSearchEntry } from '@/api/legal'

export function normalizeLegalSearch(value: string) {
  return value.normalize('NFKC').toLowerCase()
}

export function findLegalSections(entries: LegalSearchEntry[], query: string) {
  if (!query) return []
  const matchedTitles = new Set<string>()
  const results = entries.flatMap((entry) => {
    if (!matchedTitles.has(entry.slug) && normalizeLegalSearch(entry.title).includes(query)) {
      matchedTitles.add(entry.slug)
      return [{ entry, rank: 0 }]
    }
    if (normalizeLegalSearch(entry.section_title).includes(query)) return [{ entry, rank: 1 }]
    if (normalizeLegalSearch(entry.text).includes(query)) return [{ entry, rank: 2 }]
    return []
  })
  return results.sort((a, b) => a.rank - b.rank).slice(0, 20)
}

const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' })

export function excerpt(text: string, query: string, clip: boolean) {
  const match = normalizeLegalSearch(text).indexOf(query)
  if (match < 0) {
    const truncated = clip && text.length > 140
    return { before: truncated ? `${text.slice(0, 140).trimEnd()}…` : text, hit: '', after: '' }
  }

  let cursor = 0
  let start: number | undefined
  let end = text.length
  for (const { segment, index } of graphemes.segment(text)) {
    cursor += normalizeLegalSearch(segment).length
    if (start === undefined && cursor > match) start = index
    if (cursor >= match + query.length) {
      end = index + segment.length
      break
    }
  }
  if (start === undefined) return { before: text, hit: '', after: '' }
  const left = clip ? Math.max(0, start - 45) : 0
  const right = clip ? Math.min(text.length, end + 85) : text.length
  return {
    before: `${left ? '…' : ''}${text.slice(left, start)}`,
    hit: text.slice(start, end),
    after: `${text.slice(end, right)}${right < text.length ? '…' : ''}`,
  }
}
