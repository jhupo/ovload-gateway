import { readFileSync } from 'node:fs'
import process from 'node:process'
import { renderToStaticMarkup } from 'react-dom/server'
import ReactMarkdown from 'react-markdown'
import remarkGfm from 'remark-gfm'
import type { LegalSection } from '../src/api/legal-section'
import { LegalArticle } from '../src/features/legal/article'
import { legalCopy } from '../src/features/legal/copy'
import { formatLegalDate } from '../src/features/legal/date'
import printStyles from '../src/features/legal/legal-print.css?inline'

type RenderInput = {
  title: string
  version: string
  effective_at: string
  locale: 'zh' | 'en'
  sections: LegalSection[]
}

type MarkdownNode = {
  type: string
  value?: string
  url?: string
  children?: MarkdownNode[]
}

const blockedNodes = new Set(['html', 'image', 'imageReference', 'heading'])
const textBreaks = new Set(['paragraph', 'tableCell', 'listItem', 'code', 'break', 'thematicBreak'])

class InvalidMarkdown extends Error {}

function validLink(value: string) {
  if (/\s/.test(value) || value.includes('\\')) return false
  if (value.startsWith('#')) return true
  if (value.startsWith('/')) return !value.startsWith('//')
  return /^(?:https?:\/\/|mailto:).+/i.test(value) && URL.canParse(value)
}

function inspect(node: MarkdownNode, text: string[]) {
  if (blockedNodes.has(node.type)) throw new InvalidMarkdown()
  if (node.url && !validLink(node.url)) {
    throw new InvalidMarkdown()
  }
  const separatesText = textBreaks.has(node.type)
  if (separatesText) text.push(' ')
  if (node.value) text.push(node.value)
  node.children?.forEach((child) => inspect(child, text))
  if (separatesText) text.push(' ')
}

function render(input: RenderInput) {
  const copy = legalCopy[input.locale]
  const search = input.sections.map(({ markdown }) => {
    const text: string[] = []
    renderToStaticMarkup(
      <ReactMarkdown remarkPlugins={[remarkGfm, () => (tree: MarkdownNode) => inspect(tree, text)]}>
        {markdown}
      </ReactMarkdown>
    )
    return text.join('').replace(/\s+/g, ' ').trim()
  })
  const document = renderToStaticMarkup(
    <html lang={input.locale}>
      <head>
        <meta charSet='utf-8' />
        <meta httpEquiv='Content-Security-Policy' content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'" />
        <title>{input.title}</title>
        <style>{printStyles}</style>
      </head>
      <body>
        <main className='legal-pdf'>
          <header>
            <h1>{input.title}</h1>
            <p>{copy.version} {input.version}</p>
            <p>{copy.effective} <time dateTime={input.effective_at}>{formatLegalDate(input.effective_at, input.locale)}</time></p>
          </header>
          <LegalArticle sections={input.sections} />
        </main>
      </body>
    </html>
  )
  return { kind: 'rendered', html: '<!doctype html>' + document, search }
}

try {
  const input: RenderInput = JSON.parse(readFileSync(0, 'utf8'))
  process.stdout.write(JSON.stringify(render(input)))
} catch (error) {
  if (!(error instanceof InvalidMarkdown)) throw error
  process.stdout.write(JSON.stringify({ kind: 'invalid_markdown' }))
}
