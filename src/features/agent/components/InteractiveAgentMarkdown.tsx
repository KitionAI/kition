import { Fragment, memo, useMemo, useState, type MouseEvent, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

import { htmlToReactNodes, type HtmlElementOverride } from '@/lib/markdown/htmlToReact'
import { markdownToHtml, markdownToInteractiveHtml, splitMarkdownBlocks, type WorkspacePathChips } from '@/lib/markdown/markdownRenderer'
import { mermaidPlaceholderSource } from '@/lib/markdown/mermaid'
import { resolveBundledAssetURL } from '@/lib/bundledAssets'
import type { KitView } from '@kition/sdk/protocol'
import { kitOwningWorkspacePath } from '@/services/workspaceFormats'
import { AgentCodeBlock, AgentMermaidBlock } from './AgentMarkdownBlocks'
import { agentUnseenBlock } from '../lib/agentNewContent'
import { agentDocumentReference } from '../lib/agentDocumentReference'
import { agentFileName } from './agentDocumentIcon'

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

/** The host of an image that comes from the network; null for one of this computer (the runtime's, the workspace's, inline). */
function remoteImageHost(src: string) {
  let url: URL
  try {
    url = new URL(src, window.location.href)
  } catch {
    return null
  }
  const local = url.origin === window.location.origin || ['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname)
  return /^https?:$/.test(url.protocol) && !local ? url.host : null
}

/** What else of an element loads from the network by itself: another size of an image, a film's poster, a background. */
const LOADING_ATTRIBUTES = ['srcset', 'poster', 'background']

/** Takes from `element` what would load from the network by itself; an image's `src` is asked for (`RemoteImage`). */
function dropNetworkLoads(element: Element) {
  const drop = (name: string) => element.removeAttribute(name)
  for (const name of LOADING_ATTRIBUTES) if (/^\s*https?:|\/\//i.test(element.getAttribute(name) || '')) drop(name)
  if (/url\s*\(|image-set\s*\(|\\/i.test(element.getAttribute('style') || '')) drop('style')
  if (element.localName !== 'img' && remoteImageHost(element.getAttribute('src') || '')) drop('src')
}

/**
 * An image a message takes from the network, shown when the person asks. Its address may hold what the agent read (a
 * document can ask for that), and loading it would send that to the host.
 */
function RemoteImage({ src, alt, host }: { src: string; alt: string; host: string }) {
  const { t } = useTranslation('agent')
  const [shown, setShown] = useState(false)
  if (shown) return <img src={src} alt={alt} referrerPolicy="no-referrer" />
  return (
    <button type="button" className="agent-remote-image" title={src} onClick={() => setShown(true)}>
      {t('markdown.showImage', { name: alt || t('markdown.image'), host })}
    </button>
  )
}

/** A link to a document of the workspace, or to a place in it, as a document chip named by the link's text. */
function DocumentLinkChip({ href, path, text }: { href: string; path: string; text: string }) {
  const icon = DOCUMENT_CHIPS.iconFor?.(path)
  const name = text || agentFileName(path)
  return (
    <button type="button" className="agent-inline-path" data-open-path={path} data-open-link={href} title={path} aria-label={`${name}, ${path}`}>
      {icon ? <img className="agent-inline-path-icon" src={icon} alt="" aria-hidden="true" /> : null}
      <span className="agent-inline-path-name">{name}</span>
    </button>
  )
}

/**
 * Code blocks, diagrams, tables, images from the network and, with `chips`, links to documents are drawn by their own
 * components; the rest as the renderer wrote it.
 */
function overrideFor(streaming: boolean, chips: boolean): HtmlElementOverride {
  return (element, children, key) => {
    dropNetworkLoads(element)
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
    if (element.localName === 'img') {
      const src = element.getAttribute('src') || ''
      const host = remoteImageHost(src)
      return host ? <RemoteImage key={key} src={src} alt={element.getAttribute('alt') || ''} host={host} /> : undefined
    }
    if (chips && element.localName === 'a') {
      const href = element.getAttribute('href') || ''
      const reference = agentDocumentReference(href)
      return reference
        ? <DocumentLinkChip key={key} href={href} path={reference.path} text={(element.textContent || '').trim()} />
        : undefined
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
    () => htmlToReactNodes(chips ? markdownToInteractiveHtml(source, DOCUMENT_CHIPS) : markdownToHtml(source), overrideFor(streaming, chips)),
    [chips, source, streaming],
  )
  return <>{nodes}</>
})

/**
 * A message's Markdown as React elements: block by block, so a streaming reply parses only its growing last
 * block; workspace paths and links to workspace documents become document chips when `onOpenPath` is given.
 */
export function InteractiveAgentMarkdown({
  content,
  className,
  onOpenPath,
  streaming = false,
  unseen = null,
}: {
  content: string
  className: string
  /** Opens the document a chip names, at `view` when a link names a place in it. */
  onOpenPath?: (path: string, view?: KitView) => void
  /** The reply is still being written: code is not highlighted and diagrams are not drawn yet. */
  streaming?: boolean
  /** A divider drawn before the first block not seen, `seen` characters having been seen (`agentUnseenBlock`). */
  unseen?: { seen: number; divider: ReactNode } | null
}) {
  const blocks = useMemo(() => splitMarkdownBlocks(content), [content])
  const unseenAt = unseen ? agentUnseenBlock(content, blocks, unseen.seen) : null

  function handleClick(event: MouseEvent<HTMLElement>) {
    const link = (event.target as HTMLElement | null)?.closest('a[href]')?.getAttribute('href')
    // An address without a scheme is a page of Kition's own window: following it would load the app again.
    if (link && !/^[a-z][a-z0-9+.-]*:/i.test(link)) event.preventDefault()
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
    const view = agentDocumentReference(target.dataset.openLink || '')?.view
    if (view) onOpenPath(path, view)
    else onOpenPath(path)
  }

  return (
    // The document chips are buttons; this box only routes their clicks. A div, not an article: the message around
    // it is the conversation's article, named by its author.
    <div className={className} onClick={handleClick}>
      {blocks.map((source, index) => (
        <Fragment key={index}>
          {index === unseenAt ? unseen?.divider : null}
          <MarkdownBlock source={source} chips={Boolean(onOpenPath)} streaming={streaming} />
        </Fragment>
      ))}
    </div>
  )
}
