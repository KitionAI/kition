import { memo, useMemo, type MouseEvent } from 'react'

import { htmlToReactNodes, type HtmlElementOverride } from '@/lib/markdown/htmlToReact'
import { markdownToHtml, markdownToInteractiveHtml, splitMarkdownBlocks, type WorkspacePathChips } from '@/lib/markdown/markdownRenderer'
import { mermaidPlaceholderSource } from '@/lib/markdown/mermaid'
import { resolveBundledAssetURL } from '@/lib/bundledAssets'
import { kitOwningWorkspacePath } from '@/services/workspaceFormats'
import { AgentCodeBlock, AgentMermaidBlock } from './AgentMarkdownBlocks'

/** A kit's file in a message is a document chip with the kit's icon. */
const DOCUMENT_CHIPS: WorkspacePathChips = {
  isDocumentPath: (path) => Boolean(kitOwningWorkspacePath(path)),
  iconFor: (path) => {
    const kit = kitOwningWorkspacePath(path)
    return kit ? resolveBundledAssetURL(`kit-icons/${kit.name}-small.svg`) : null
  },
}

function codeLanguage(code: Element) {
  const match = /(?:^|\s)language-([^\s]+)/.exec(code.getAttribute('class') || '')
  return match ? match[1] : ''
}

/** Code blocks, diagrams and tables are drawn by their own components; the rest as the renderer wrote it. */
function overrideFor(streaming: boolean): HtmlElementOverride {
  return (element, children, key) => {
    const source = mermaidPlaceholderSource(element)
    if (source) return <AgentMermaidBlock key={key} source={source} streaming={streaming} />
    if (element.localName === 'pre') {
      const code = element.firstElementChild
      if (code?.localName !== 'code' || element.childElementCount !== 1) return undefined
      return (
        <AgentCodeBlock
          key={key}
          code={(code.textContent || '').replace(/\n$/, '')}
          language={codeLanguage(code)}
          streaming={streaming}
        />
      )
    }
    if (element.localName === 'table') {
      // A wide table scrolls on its own, not the message.
      return (
        <div key={key} className="agent-table-scroll" data-testid="agent-table-scroll">
          <table>{children()}</table>
        </div>
      )
    }
    return undefined
  }
}

/** One top-level block of a message; it renders again only when its own source changes. */
const MarkdownBlock = memo(function MarkdownBlock({ source, chips, streaming }: {
  source: string
  chips: boolean
  streaming: boolean
}) {
  const nodes = useMemo(
    () => htmlToReactNodes(chips ? markdownToInteractiveHtml(source, DOCUMENT_CHIPS) : markdownToHtml(source), overrideFor(streaming)),
    [chips, source, streaming],
  )
  return <>{nodes}</>
})

/**
 * A message's Markdown as React elements: block by block, so a streaming reply parses only its growing last
 * block; workspace paths become document chips when `onOpenPath` is given.
 */
export function InteractiveAgentMarkdown({
  content,
  className,
  onOpenPath,
  streaming = false,
}: {
  content: string
  className: string
  onOpenPath?: (path: string) => void
  /** The reply is still being written: code is not highlighted and diagrams are not drawn yet. */
  streaming?: boolean
}) {
  const blocks = useMemo(() => splitMarkdownBlocks(content), [content])

  function handleClick(event: MouseEvent<HTMLElement>) {
    if (!onOpenPath) {
      return
    }
    const target = (event.target as HTMLElement | null)?.closest<HTMLElement>(
      '[data-open-path]',
    )
    const path = String(target?.dataset.openPath || '').trim()
    if (!target || !path) {
      return
    }
    event.preventDefault()
    event.stopPropagation()
    onOpenPath(path)
  }

  return (
    // The document chips are buttons; the article only routes their clicks.
    <article className={className} onClick={handleClick}>
      {blocks.map((source, index) => (
        <MarkdownBlock key={index} source={source} chips={Boolean(onOpenPath)} streaming={streaming} />
      ))}
    </article>
  )
}
