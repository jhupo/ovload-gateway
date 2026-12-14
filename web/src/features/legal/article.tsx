import { memo, type ReactNode } from 'react'
import ReactMarkdown from 'react-markdown'
import remarkGfm from 'remark-gfm'
import type { LegalSection } from '@/api/legal-section'

const articlePlugins = [remarkGfm]
const forbiddenElements = ['img', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'input']
const markdownComponents = {
  table: ({ children }: { children?: ReactNode }) => (
    <div className='legal-table' tabIndex={0}>
      <table>{children}</table>
    </div>
  ),
}

export const LegalArticle = memo(function LegalArticle({ sections }: { sections: readonly LegalSection[] }) {
  return (
    <div className='legal-prose'>
      {sections.map(({ id, level, title, markdown }) => {
        const Heading = level === 2 ? 'h2' : 'h3'
        return (
          <div key={id}>
            <Heading id={id} tabIndex={-1}>{title}</Heading>
            <ReactMarkdown
              skipHtml
              disallowedElements={forbiddenElements}
              unwrapDisallowed
              components={markdownComponents}
              remarkPlugins={articlePlugins}
            >
              {markdown}
            </ReactMarkdown>
          </div>
        )
      })}
    </div>
  )
})
