import { expect, test } from 'vitest'
import { markdownToSections, sectionsToMarkdown } from './markdown'

test('serializes and parses legal sections', () => {
  const sections = [
    { level: 2, title: 'Terms', markdown: 'First paragraph.\n\nSecond paragraph.' },
    { level: 3, title: 'Scope', markdown: 'Details.' },
  ] as const
  const markdown = sectionsToMarkdown(sections)
  expect(markdown).toBe('## Terms\n\nFirst paragraph.\n\nSecond paragraph.\n\n### Scope\n\nDetails.')
  expect(markdownToSections(markdown, 'Document')).toEqual(sections)
})

test('uses the document title for unheaded text and preambles', () => {
  expect(markdownToSections('Plain text.', ' Document ')).toEqual([
    { level: 2, title: 'Document', markdown: 'Plain text.' },
  ])
  expect(markdownToSections(' Intro\r\n\r\n### Scope ###\r\nDetails.', 'Document')).toEqual([
    { level: 2, title: 'Document', markdown: ' Intro' },
    { level: 3, title: 'Scope', markdown: 'Details.' },
  ])
})

test('drops empty sections and promotes the first retained heading', () => {
  expect(markdownToSections('## Empty\n\n### Scope\nDetails.\n\n## Empty too', 'Document')).toEqual([
    { level: 2, title: 'Scope', markdown: 'Details.' },
  ])
  expect(markdownToSections('## Empty', 'Document')).toEqual([])
  expect(markdownToSections('## \n\n', 'Document')).toEqual([])
})

test('keeps headings inside both kinds of fenced code blocks', () => {
  const code = '````md\n```\n## Example\n````\n\n~~~md\n### Example\n~~~~'
  expect(markdownToSections(`## Code\n\n${code}\n\n### Scope\nDetails.`, 'Document')).toEqual([
    { level: 2, title: 'Code', markdown: code },
    { level: 3, title: 'Scope', markdown: 'Details.' },
  ])
})
