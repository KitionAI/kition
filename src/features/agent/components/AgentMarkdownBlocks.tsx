import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react'
import { useTranslation } from 'react-i18next'
import { htmlToReactNodes } from '@/lib/markdown/htmlToReact'
import { renderMermaid } from '@/lib/markdown/mermaid'
import { AgentCopyButton } from './AgentCopyButton'

type Highlighter = typeof import('../lib/agentCodeHighlight')
let highlighter: Promise<Highlighter> | null = null
const loadHighlighter = () => (highlighter ??= import('../lib/agentCodeHighlight'))

/** Whether the element has come into view (it stays true from then on); `true` where nothing can tell. */
function useSeen(ref: RefObject<HTMLElement | null>, enabled: boolean) {
  const [seen, setSeen] = useState(false)
  useEffect(() => {
    const element = ref.current
    if (!enabled || seen || !element) return
    if (typeof IntersectionObserver === 'undefined') {
      setSeen(true)
      return
    }
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        setSeen(true)
        observer.disconnect()
      }
    }, { rootMargin: '200px 0px' })
    observer.observe(element)
    return () => observer.disconnect()
  }, [enabled, ref, seen])
  return seen
}

/**
 * A fenced code block: its language and a Copy button above the code. The code is highlighted once the block has
 * scrolled into view, and not while the reply still streams.
 */
export function AgentCodeBlock({ code, language, streaming }: { code: string; language: string; streaming: boolean }) {
  const { t } = useTranslation('agent')
  const ref = useRef<HTMLDivElement | null>(null)
  const seen = useSeen(ref, Boolean(language) && !streaming)
  const [highlighted, setHighlighted] = useState<{ code: string; html: string } | null>(null)

  useEffect(() => {
    if (!seen || streaming || !language) return
    let current = true
    loadHighlighter()
      .then(({ highlightAgentCode }) => {
        const html = highlightAgentCode(code, language)
        if (current && html !== null) setHighlighted({ code, html })
      })
      .catch(() => undefined)
    return () => { current = false }
  }, [code, language, seen, streaming])

  const body: ReactNode = highlighted?.code === code ? htmlToReactNodes(highlighted.html) : code
  return (
    <div ref={ref} className="agent-code-block" data-testid="agent-code-block">
      <div className="agent-code-block-head">
        <span className="agent-code-block-language">{language || t('markdown.code')}</span>
        <AgentCopyButton
          text={() => code}
          label={t('markdown.copyCode')}
          className="agent-code-block-copy"
          testId="agent-code-copy"
        />
      </div>
      <pre>
        <code
          className={language ? `language-${language}` : undefined}
          data-highlighted={highlighted?.code === code ? 'true' : undefined}
        >
          {body}
        </code>
      </pre>
    </div>
  )
}

/** A Mermaid diagram, drawn once it has scrolled into view; until then, and when it does not parse, its source. */
export function AgentMermaidBlock({ source, streaming }: { source: string; streaming: boolean }) {
  const ref = useRef<HTMLDivElement | null>(null)
  const svgHost = useRef<HTMLDivElement | null>(null)
  const seen = useSeen(ref, !streaming)
  const [drawn, setDrawn] = useState<{ source: string; svg: string } | null>(null)
  const [failed, setFailed] = useState('')

  useEffect(() => {
    if (!seen || streaming || drawn?.source === source) return
    let current = true
    renderMermaid(source)
      .then((svg) => {
        if (!current) return
        setDrawn({ source, svg })
        setFailed('')
      })
      .catch((error: unknown) => { if (current) setFailed(error instanceof Error ? error.message : String(error)) })
    return () => { current = false }
  }, [drawn?.source, seen, source, streaming])

  const svg = drawn?.source === source ? drawn.svg : ''
  // Mermaid draws the diagram as one SVG document; it is placed as a node, not as HTML text.
  useLayoutEffect(() => {
    const host = svgHost.current
    if (!host || !svg) return
    const parsed = new DOMParser().parseFromString(svg, 'text/html').body.firstElementChild
    host.replaceChildren(...(parsed ? [document.importNode(parsed, true)] : []))
  }, [svg])

  return (
    <div
      ref={ref}
      className="kition-mermaid"
      data-mermaid-rendered={svg ? 'true' : undefined}
      data-mermaid-error={failed || undefined}
    >
      {svg ? <div ref={svgHost} className="kition-mermaid-svg" /> : <pre><code className="language-mermaid">{source}</code></pre>}
    </div>
  )
}
