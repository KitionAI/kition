import { parseKitView, type KitView } from '@kition/sdk/protocol'
import { isWorkspaceDocumentPath } from '@/lib/markdown/workspaceDocumentPath'
import { kitOwningWorkspacePath } from '@/services/workspaceFormats'

/** A document a reply links to, and the place in it (KitLinks `view`) when the link names one. */
export type AgentDocumentReference = { path: string; view: KitView | null }

const NUMBERED = new Set(['slide', 'page', 'time'])

/** What tells an agent the form `agentDocumentReference` reads. */
export const AGENT_DOCUMENT_REFERENCE_HINT = [
  'When your reply names a document, or a place in it, write a Markdown link the person can click to go there:',
  '- a document: `[name](<path>)`, with its workspace path between the angle brackets;',
  '- a slide, a page or a cell: `[name](<path#slide=3>)`, `[name](<path#page=2>)`, `[name](<path#sheet=Budget&cell=B4>)`;',
  '- one object: `[name](<path#objectId=ID>)`, with the id a tool result gave you. Never make up an id.',
].join('\n')

/** Text of a link's address: its percent escapes decoded, a `%` that starts none kept. */
function decoded(text: string) {
  return text.replace(/(?:%[0-9a-f]{2})+/gi, (escapes) => {
    try {
      return decodeURIComponent(escapes)
    } catch {
      return escapes
    }
  })
}

function documentPath(text: string) {
  const path = decoded(text).trim().replace(/\\/g, '/').replace(/^(?:\.\/)+/, '')
  if (path.split('/').includes('..')) return null
  return isWorkspaceDocumentPath(path, (candidate) => Boolean(kitOwningWorkspacePath(candidate))) ? path : null
}

/** The place `text` (`slide=3`, `sheet=Budget&cell=B4`) names, with the members of a KitLinks `view`; `null` for none. */
function placeOf(text: string): KitView | null {
  return parseKitView(Object.fromEntries(text.split('&').map((member) => {
    const [name, ...rest] = member.split('=')
    const value = decoded(rest.join('='))
    return [name, NUMBERED.has(name) ? Number(value) : value]
  })))
}

/**
 * The document of the workspace a link's address names, `path` or `path#member=value&…`; `null` for any other
 * address. What is not understood of a place is left out: the document still opens.
 */
export function agentDocumentReference(href: string): AgentDocumentReference | null {
  if (/^[a-z][a-z0-9+.-]*:/i.test(href)) return null
  const hash = href.lastIndexOf('#')
  const path = hash < 0 ? null : documentPath(href.slice(0, hash))
  if (path) return { path, view: kitOwningWorkspacePath(path) ? placeOf(href.slice(hash + 1)) : null }
  // A file's name may hold a `#`.
  const whole = documentPath(href)
  return whole ? { path: whole, view: null } : null
}
