import { useEffect, useRef, type MouseEvent } from 'react'

import { markdownToHtml, markdownToInteractiveHtml, type WorkspacePathChips } from '@/lib/markdown/markdownRenderer'
import { hydrateMermaidBlocks } from '@/lib/markdown/mermaid'
import { resolveBundledAssetURL } from '@/lib/bundledAssets'
import { kitOwningWorkspacePath } from '@/services/workspaceFormats'

/** A kit's file in a message is a document chip with the kit's icon. */
const DOCUMENT_CHIPS: WorkspacePathChips = {
  isDocumentPath: (path) => Boolean(kitOwningWorkspacePath(path)),
  iconFor: (path) => {
    const kit = kitOwningWorkspacePath(path)
    return kit ? resolveBundledAssetURL(`kit-icons/${kit.name}-small.svg`) : null
  },
}

export function InteractiveAgentMarkdown({
  content,
  className,
  onOpenPath,
}: {
  content: string
  className: string
  onOpenPath?: (path: string) => void
}) {
  const ref = useRef<HTMLElement | null>(null)
  const html = onOpenPath
    ? markdownToInteractiveHtml(content, DOCUMENT_CHIPS)
    : markdownToHtml(content)

  useEffect(() => {
    void hydrateMermaidBlocks(ref.current)
  }, [html])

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
    <article
      ref={ref}
      className={className}
      dangerouslySetInnerHTML={{ __html: html }}
      onClick={handleClick}
    />
  )
}
