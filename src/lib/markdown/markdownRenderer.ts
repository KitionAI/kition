/**
 * Markdown rendering service
 *
 * Converts Markdown to HTML.
 */
import katex from 'katex'
import 'katex/dist/katex.min.css'
import { marked, Renderer } from 'marked'
import { copiedStrongLabels } from './markdownStrong'
import { sanitizeRenderedHtml } from './htmlSanitizer'
import { buildMermaidPlaceholderHtml } from './mermaid'

marked.use(copiedStrongLabels)

// Configure marked
marked.setOptions({
  gfm: true,        // GitHub Flavored Markdown
  breaks: true,     // newline becomes <br>
})

const mermaidRenderer = new Renderer()
const defaultCodeRenderer = mermaidRenderer.code.bind(mermaidRenderer)
mermaidRenderer.code = function code(code, infostring, escaped) {
  const lang = (infostring || '').trim().split(/\s+/)[0]
  if (lang === 'mermaid') {
    return buildMermaidPlaceholderHtml(code)
  }
  return defaultCodeRenderer(code, infostring, escaped)
}
marked.use({ renderer: mermaidRenderer })

function renderKatex(tex: string, displayMode: boolean): string {
  try {
    const html = katex.renderToString(tex, {
      displayMode,
      throwOnError: false,
      output: 'html',
    })
    return displayMode ? `<div class="kition-math-block">${html}</div>` : html
  } catch (err) {
    const tag = displayMode ? 'div' : 'span'
    const msg = (err as Error)?.message ?? 'KaTeX error'
    return `<${tag} class="kition-math-error">${msg}</${tag}>`
  }
}

const blockMath = {
  name: 'blockMath',
  level: 'block' as const,
  start(src: string): number | undefined {
    const idx = src.indexOf('$$')
    return idx === -1 ? undefined : idx
  },
  tokenizer(src: string) {
    const match = /^\$\$([\s\S]+?)\$\$(?:\n|$)/.exec(src)
    if (!match) return undefined
    const text = match[1].trim()
    if (!text) return undefined
    return { type: 'blockMath', raw: match[0], text }
  },
  renderer(token: { text: string }): string {
    return renderKatex(token.text, true)
  },
}

const inlineMath = {
  name: 'inlineMath',
  level: 'inline' as const,
  start(src: string): number | undefined {
    const idx = src.indexOf('$')
    return idx === -1 ? undefined : idx
  },
  tokenizer(src: string) {
    if (!src.startsWith('$') || src.startsWith('$$')) return undefined
    const afterOpen = src[1]
    if (!afterOpen || /\s/.test(afterOpen)) return undefined
    let i = 1
    while (i < src.length) {
      const ch = src[i]
      if (ch === '\n') return undefined
      if (ch === '$' && src[i - 1] !== '\\') {
        if (src[i + 1] === '$') {
          i += 2
          continue
        }
        const before = src[i - 1] ?? ''
        if (/\s/.test(before)) {
          i += 1
          continue
        }
        const raw = src.slice(0, i + 1)
        const text = src.slice(1, i)
        if (!text.trim()) return undefined
        return { type: 'inlineMath', raw, text }
      }
      i += 1
    }
    return undefined
  },
  renderer(token: { text: string }): string {
    return renderKatex(token.text, false)
  },
}

marked.use({ extensions: [blockMath, inlineMath] })

/**
 * Adds async loading attributes to images so long docs don't block first paint.
 */
export function applyAsyncImageAttributes(html: string): string {
  if (!html) return ''

  return html.replace(/<img\b([^>]*)>/gi, (_match, attrs = '') => {
    const rawAttrs = String(attrs)
    const selfClosing = /\/\s*$/.test(rawAttrs)
    const trimmedAttrs = rawAttrs.replace(/\/\s*$/, '').trim()
    const nextAttrs = [trimmedAttrs]

    if (!/(^|\s)loading\s*=/i.test(trimmedAttrs)) {
      nextAttrs.push('loading="lazy"')
    }
    if (!/(^|\s)decoding\s*=/i.test(trimmedAttrs)) {
      nextAttrs.push('decoding="async"')
    }
    if (!/(^|\s)fetchpriority\s*=/i.test(trimmedAttrs)) {
      nextAttrs.push('fetchpriority="low"')
    }

    return `<img ${nextAttrs.filter(Boolean).join(' ')}${selfClosing ? ' /' : ''}>`
  })
}

function stripEmptyParagraphs(html: string): string {
  if (!html) return ''

  return html.replace(/<p>(?:\s|&nbsp;|<br\s*\/?>)*<\/p>/gi, '')
}

/**
 * Convert Markdown to HTML
 */
export function markdownToHtml(markdown: string): string {
  if (!markdown) return ''
  const renderedHtml = marked.parse(markdown) as string
  return stripEmptyParagraphs(applyAsyncImageAttributes(sanitizeRenderedHtml(renderedHtml)))
}

const workspacePathExtensionPattern = /\.(?:md|markdown|kitable|txt|html|htm|json|csv|tsv|docx|xlsx|xls|pptx|ppt|pdf|png|jpe?g|gif|webp|svg|mp4|mov|webm|mp3|wav|m4a)$/i

/** Whether `path` (with `/`) reads as a document of the workspace: a relative path with an extension Kition opens. */
export function isWorkspaceDocumentPath(path: string, isDocumentPath?: (path: string) => boolean) {
  if (!path || path.startsWith('/') || path.includes('://') || /^[a-z]:\//i.test(path)) return false
  return workspacePathExtensionPattern.test(path) || Boolean(isDocumentPath?.(path))
}

function isLikelyWorkspacePath(value: string, isDocumentPath?: (path: string) => boolean) {
  const normalized = String(value || '').trim().replace(/\\/g, '/')
  return !/[<>"']/.test(normalized) && isWorkspaceDocumentPath(normalized, isDocumentPath)
}

function escapeHtmlAttribute(value: string) {
  return String(value || '')
    .replace(/&/g, '&amp;')
    .replace(/"/g, '&quot;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
}

/** How the workspace paths of an interactive message become document chips. */
export type WorkspacePathChips = {
  /** Whether a path with an extension the defaults do not know is a document (a kit's file). */
  isDocumentPath?: (path: string) => boolean
  /** The icon a chip shows for the path (an image URL), if any. */
  iconFor?: (path: string) => string | null
}

/**
 * Turns each workspace path in a code span into a document chip: the file's name and its icon, the whole path in
 * its tooltip and accessible name, a button whose `data-open-path` the message's click handler opens.
 */
export function linkifyWorkspacePathsInHtml(html: string, chips: WorkspacePathChips = {}): string {
  if (!html) return ''

  return html.replace(/<code>([^<]+)<\/code>/gi, (match, rawValue = '') => {
    const value = String(rawValue || '').trim()
    if (!isLikelyWorkspacePath(value, chips.isDocumentPath)) {
      return match
    }
    const path = value.replace(/\\/g, '/')
    const escapedPath = escapeHtmlAttribute(path)
    const name = path.split('/').filter(Boolean).pop() || path
    const icon = chips.iconFor?.(path)
    const iconHtml = icon ? `<img class="agent-inline-path-icon" src="${escapeHtmlAttribute(icon)}" alt="" aria-hidden="true">` : ''
    return `<button type="button" class="agent-inline-path" data-open-path="${escapedPath}" title="${escapedPath}" aria-label="${escapedPath}">${iconHtml}<span class="agent-inline-path-name">${name}</span></button>`
  })
}

/**
 * The top-level blocks of `markdown` (paragraphs, lists, code, tables), each as its source, so a message that grows
 * while it streams parses only its last block again. Text with reference-style link definitions stays one block,
 * since a block on its own would lose the definitions.
 */
export function splitMarkdownBlocks(markdown: string): string[] {
  if (!markdown) return []
  const tokens = marked.lexer(markdown)
  if (Object.keys(tokens.links || {}).length) return [markdown]
  return tokens.filter((token) => token.type !== 'space').map((token) => token.raw)
}

export function markdownToInteractiveHtml(markdown: string, chips: WorkspacePathChips = {}): string {
  return linkifyWorkspacePathsInHtml(markdownToHtml(markdown), chips)
}
