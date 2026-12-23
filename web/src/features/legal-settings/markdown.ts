type MarkdownSection = { level: 2 | 3; title: string; markdown: string }

export function sectionsToMarkdown(sections: readonly MarkdownSection[]): string {
  return sections.map(({ level, title, markdown }) => (
    `${'#'.repeat(level)} ${title}\n\n${markdown}`
  )).join('\n\n')
}

export function markdownToSections(markdown: string, fallbackTitle: string) {
  const sections: MarkdownSection[] = []
  let title = fallbackTitle.trim()
  let level: 2 | 3 = 2
  let body: string[] = []
  let fence: string | undefined
  function flush() {
    // Keep indentation in code blocks while discarding blank separator lines.
    const first = body.findIndex((line) => line.trim())
    if (title && first !== -1) {
      let end = body.length
      while (!body[end - 1].trim()) end--
      sections.push({ title, level: sections.length ? level : 2, markdown: body.slice(first, end).join('\n') })
    }
    body = []
  }
  for (const line of markdown.split(/\r\n?|\n/)) {
    const code = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line)
    if (fence) {
      if (code && code[1].startsWith(fence) && !code[2].trim()) fence = undefined
    } else if (code && (code[1][0] === '~' || !code[2].includes('`'))) {
      fence = code[1]
    } else {
      const heading = /^ {0,3}(#{2,3})(?:[ \t]+(.*))?$/.exec(line)
      if (heading) {
        flush()
        title = heading[2]?.replace(/(?:^|[ \t]+)#+[ \t]*$/, '').trim() || fallbackTitle.trim()
        level = heading[1].length === 3 ? 3 : 2
        continue
      }
    }
    body.push(line)
  }
  flush()
  return sections
}
