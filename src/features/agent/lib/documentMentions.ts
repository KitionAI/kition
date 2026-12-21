import type {
  WorkspaceDocumentFormat,
  WorkspaceDocumentTreeItem,
} from '@/services/desktop'
import { kitEditingExtension, type KitCatalogEntry } from '@/lib/kitCatalog'
import { hostFormatExtensions, inferWorkspaceItemFormat, kitForWorkspaceFormat } from '@/services/workspaceFormats'
import { getWorkspaceItemTitle } from '@/features/workspace/lib/workspace'

export type AgentMentionableDocument = {
  kind: 'file' | 'folder'
  path: string
  name: string
  title: string
  format?: WorkspaceDocumentFormat
  /** Its size in bytes, when the workspace listing has it. */
  size?: number
}

export type AgentMentionSegment =
  | { type: 'text'; value: string }
  | { type: 'mention'; raw: string; path: string }

export type AgentMentionQuery = {
  query: string
  start: number
  end: number
}

export type AgentMentionSearchInput = {
  documents: AgentMentionableDocument[]
  query: string
  currentDocumentPath?: string
  contextPaths?: string[]
}

/** Kition's own formats a turn can mention; every file a kit of this build edits can be mentioned too. */
const mentionableFormats = new Set<WorkspaceDocumentFormat>([
  'markdown',
  'text',
  'html',
  'json',
  'csv',
  'image',
  'pdf',
  'pptx',
  'docx',
  'xlsx',
])

const binaryAttachmentFormats = new Set<WorkspaceDocumentFormat>([
  'image',
  'pdf',
  'pptx',
  'docx',
  'xlsx',
])

/** Kition's own text formats the agent reads with document_read and writes with document_write. */
const plainTextFormats = new Set<WorkspaceDocumentFormat>(['text', 'html', 'json', 'csv'])

function extensionOf(path: string) {
  const name = path.split(/[\\/]/).pop() ?? ''
  const dot = name.lastIndexOf('.')
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : ''
}

export function isBinaryAttachmentMention(
  format: WorkspaceDocumentFormat | undefined,
  path: string,
) {
  if (format && binaryAttachmentFormats.has(format)) {
    return true
  }
  return hostFormatExtensions(binaryAttachmentFormats).includes(extensionOf(path))
}

/**
 * A file a kit opens, and the agent tools that edit it (`<prefix>_inspect`, `_commands`, `_run`),
 * as the prompt names them: from the kit's manifest (the kit catalog), as the runtime's kit
 * definitions are (`crates/kition-kits/src/definitions.rs`).
 */
type KitFileKind = {
  kit: KitCatalogEntry
  prefix: string
  /** `a layered image`. */
  one: string
  /** `layered images`. */
  many: string
}

function kitFileKindOf(kit: KitCatalogEntry | undefined): KitFileKind | null {
  if (!kit?.agentPrefix) return null
  return { kit, prefix: kit.agentPrefix, one: `${/^[aeiou]/i.test(kit.noun) ? 'an' : 'a'} ${kit.noun}`, many: `${kit.noun}s` }
}

/**
 * The kit that opens a file, by its workspace format or extension. An office or portable file
 * Kition attaches to the turn (a PDF, a Word document), and a plain text file the agent writes
 * itself (HTML, JSON), is no kit file here, whichever kit edits it.
 */
function kitFileKind(format: WorkspaceDocumentFormat | undefined, path: string): KitFileKind | null {
  const inferred = inferWorkspaceItemFormat(path)
  if ([format, inferred].some((each) => each && (binaryAttachmentFormats.has(each) || plainTextFormats.has(each)))) return null
  return kitFileKindOf(kitForWorkspaceFormat(format) ?? kitEditingExtension(extensionOf(path)))
}

/** The file opens in a kit whose files are not text: the agent edits it only with the kit's tools. */
export function isBinaryKitFile(format: WorkspaceDocumentFormat | undefined, path: string) {
  const kind = kitFileKind(format, path)
  return Boolean(kind && !kind.kit.text)
}

function kitToolsHint(kind: KitFileKind) {
  if (kind.kit.text) {
    return `Read it with document_read and change it with ${kind.prefix}_commands and ${kind.prefix}_run; never with document_write or apply_patch.`
  }
  return `Inspect it with ${kind.prefix}_inspect and edit it with ${kind.prefix}_commands and ${kind.prefix}_run; never use document_read or document_write on it, because it is binary ${kind.kit.noun} data.`
}

/**
 * The kit that edits a file, for an agent on this computer: any file a kit edits, office files
 * included. Such an agent reads and changes it only through the kit's tools on Kition's MCP
 * server; nothing but images is attached to its turn.
 */
function externalKitKind(format: WorkspaceDocumentFormat | undefined, path: string): KitFileKind | null {
  if ([format, inferWorkspaceItemFormat(path)].some((each) => each && plainTextFormats.has(each))) return null
  return kitFileKindOf(kitForWorkspaceFormat(format) ?? kitEditingExtension(extensionOf(path)))
}

function isImage(format: WorkspaceDocumentFormat | undefined, path: string) {
  return format === 'image' || inferWorkspaceItemFormat(path) === 'image'
}

/** One file for an agent on this computer: what it is and which of Kition's tools read and change it. */
function externalFileHint(format: WorkspaceDocumentFormat | undefined, path: string) {
  if (isImage(format, path)) return 'an image, attached to this message as a picture.'
  const kind = externalKitKind(format, path)
  if (!kind) return 'a file you read with your own tools.'
  const tool = (action: string) => `${kind.prefix}_${action}`
  return `${kind.one} open in ${kind.kit.title}: read it with ${tool('inspect')}; change it with ${tool('commands')}, ${tool('run')} and ${tool('check')} (Kition's MCP tools). Never unzip, read or write the file itself.`
}

/**
 * The `<kition-context>` lines for an agent on this computer (Codex, Grok, Antigravity): the open
 * document and the ones the person mentions, each with the Kition tools for it. The rules that
 * hold for every kit file come with the agent's session from the runtime
 * (`crates/kition-agent/src/external/guide.rs`).
 */
export function buildExternalAgentPromptContext(input: {
  activeDocumentPath?: string
  activeDocumentFormat?: WorkspaceDocumentFormat
  referencedDocuments: AgentMentionableDocument[]
  unresolvedTokens?: string[]
}) {
  const lines: string[] = []
  const activeDocumentPath = String(input.activeDocumentPath || '').trim()
  if (activeDocumentPath) {
    lines.push(`Current document: ${activeDocumentPath}`)
    lines.push(`It is ${externalFileHint(input.activeDocumentFormat, activeDocumentPath)}`)
    lines.push('"This document" means this one; do not ask which document the user means.')
  }
  const files = input.referencedDocuments.filter(
    (document) => document.kind !== 'folder' && document.path !== activeDocumentPath,
  )
  if (files.length) {
    lines.push('Documents the user mentions:')
    for (const document of files) {
      lines.push(`- ${document.path}: ${externalFileHint(document.format, document.path)}`)
    }
  }
  const folders = input.referencedDocuments.filter((document) => document.kind === 'folder')
  if (folders.length) {
    lines.push('Folders the user mentions:')
    for (const folder of folders) {
      lines.push(`- ${folder.path}`)
    }
  }
  if (input.unresolvedTokens?.length) {
    lines.push(
      `Unresolved @mentions: ${input.unresolvedTokens.join(', ')}. If needed, ask for a clearer file selection instead of guessing.`,
    )
  }
  return lines.join('\n')
}

export function flattenMentionableWorkspaceDocuments(
  items: WorkspaceDocumentTreeItem[],
): AgentMentionableDocument[] {
  const documents: AgentMentionableDocument[] = []

  function visit(entries: WorkspaceDocumentTreeItem[]) {
    for (const entry of entries) {
      if (entry.type === 'folder') {
        documents.push({
          kind: 'folder',
          path: entry.path,
          name: entry.name,
          title: getWorkspaceItemTitle(entry.name),
        })
        visit(entry.children || [])
        continue
      }
      if (!isMentionableWorkspaceFormat(entry.format, entry.path)) {
        continue
      }
      documents.push({
        kind: 'file',
        path: entry.path,
        name: entry.name,
        title: getWorkspaceItemTitle(entry.name),
        format: entry.format,
        ...(entry.size !== undefined ? { size: entry.size } : {}),
      })
    }
  }

  visit(items)
  return documents
}

function isMentionableWorkspaceFormat(
  format: WorkspaceDocumentFormat | undefined,
  path: string,
) {
  if (format && mentionableFormats.has(format)) {
    return true
  }
  return isMentionableExtension(extensionOf(path))
}

function isMentionableExtension(extension: string) {
  return hostFormatExtensions(mentionableFormats).includes(extension) || Boolean(kitEditingExtension(extension))
}

export function extractAgentDocumentMentionTokens(content: string) {
  const tokens: string[] = []
  const pattern = /@\{([^}\n]+)\}/g
  let match: RegExpExecArray | null = null
  while ((match = pattern.exec(content)) !== null) {
    const token = String(match[1] || '').trim()
    if (token) {
      tokens.push(token)
    }
  }
  return tokens
}

export function getUniqueAgentDocumentMentionPaths(content: string) {
  return Array.from(new Set(extractAgentDocumentMentionTokens(content)))
}

export function stripAgentDocumentMentions(content: string) {
  const contentWithoutTrailingMentionLine = content.replace(
    /(?:^|\n)[ \t]*(?:@\{[^}\n]+\}[ \t]*)+$/,
    '',
  )
  return contentWithoutTrailingMentionLine
    .replace(/@\{([^}\n]+)\}/g, '')
    .replace(/[ \t]+(?=\n)/g, '')
    .replace(/[ \t]{2,}/g, ' ')
}

export function buildAgentDraftWithDocumentMentions(
  content: string,
  paths: string[],
) {
  const uniquePaths = Array.from(
    new Set(paths.map((path) => path.trim()).filter(Boolean)),
  )
  if (!uniquePaths.length) {
    return content
  }
  const body = content.replace(/\n[ \t]*$/, '')
  const mentionLine = uniquePaths.map((path) => `@{${path}}`).join(' ')
  return body ? `${body}\n${mentionLine}` : mentionLine
}

export function removeAgentDocumentMention(content: string, path: string) {
  const nextPaths = getUniqueAgentDocumentMentionPaths(content).filter(
    (candidate) => candidate !== path,
  )
  return buildAgentDraftWithDocumentMentions(
    stripAgentDocumentMentions(content),
    nextPaths,
  )
}

export function parseAgentMentionSegments(content: string): AgentMentionSegment[] {
  const segments: AgentMentionSegment[] = []
  const pattern = /@\{([^}\n]+)\}/g
  let cursor = 0
  let match: RegExpExecArray | null = null
  while ((match = pattern.exec(content)) !== null) {
    if (match.index > cursor) {
      segments.push({
        type: 'text',
        value: content.slice(cursor, match.index),
      })
    }
    const path = String(match[1] || '').trim()
    segments.push({
      type: 'mention',
      raw: match[0],
      path,
    })
    cursor = match.index + match[0].length
  }
  if (cursor < content.length) {
    segments.push({
      type: 'text',
      value: content.slice(cursor),
    })
  }
  return segments
}

export function findAgentMentionQuery(
  content: string,
  caret: number,
): AgentMentionQuery | null {
  const safeCaret = Math.max(0, Math.min(content.length, caret))
  const prefix = content.slice(0, safeCaret)
  const tokenStart = prefix.lastIndexOf('@')
  if (tokenStart < 0 || prefix.slice(tokenStart).includes('\n')) {
    return null
  }
  if (tokenStart > 0 && !/[\s([{]/.test(prefix[tokenStart - 1])) {
    return null
  }
  const candidate = prefix.slice(tokenStart)
  if (candidate.startsWith('@{')) {
    if (candidate.includes('}')) {
      return null
    }
    return {
      query: candidate.slice(2),
      start: tokenStart,
      end: safeCaret,
    }
  }
  if (candidate.length === 1) {
    return {
      query: '',
      start: tokenStart,
      end: safeCaret,
    }
  }
  return {
    query: candidate.slice(1),
    start: tokenStart,
    end: safeCaret,
  }
}

function normalizeMentionSearchValue(value: string) {
  return value.normalize('NFKC').trim().toLowerCase()
}

function normalizeMentionDocumentPath(value: string) {
  return value.trim()
    .replace(/\\/g, '/')
    .replace(/^\.\//, '')
}

export function resolveAgentMentionDocumentPath(
  documents: AgentMentionableDocument[],
  path: string,
) {
  const normalizedPath = normalizeMentionDocumentPath(path)
  if (!normalizedPath) {
    return ''
  }
  const exactMatch = documents.find(
    (document) => normalizeMentionDocumentPath(document.path) === normalizedPath,
  )
  if (exactMatch) {
    return exactMatch.path
  }
  const foldedPath = normalizedPath.toLowerCase()
  const foldedMatches = documents.filter(
    (document) => normalizeMentionDocumentPath(document.path).toLowerCase() === foldedPath,
  )
  return foldedMatches.length === 1 ? foldedMatches[0].path : normalizedPath
}

function withoutMentionableExtension(value: string) {
  const extension = extensionOf(value)
  return extension && isMentionableExtension(extension) ? value.slice(0, -(extension.length + 1)) : value
}

function scoreMentionDocument(document: AgentMentionableDocument, query: string) {
  if (!query) {
    return 100
  }
  const title = normalizeMentionSearchValue(document.title)
  const name = normalizeMentionSearchValue(document.name)
  const nameWithoutExtension = normalizeMentionSearchValue(withoutMentionableExtension(document.name))
  const path = normalizeMentionSearchValue(document.path)
  const pathParts = path.split('/').filter(Boolean)
  if (title === query || nameWithoutExtension === query || name === query) return 0
  if (title.startsWith(query)) return 10
  if (nameWithoutExtension.startsWith(query) || name.startsWith(query)) return 20
  if (pathParts.some((part) => part.startsWith(query))) return 30
  if (title.includes(query)) return 40
  if (nameWithoutExtension.includes(query) || name.includes(query)) return 50
  if (path.includes(query)) return 60
  const terms = query.split(/\s+/).filter(Boolean)
  if (terms.length > 1 && terms.every((term) => `${title} ${name} ${path}`.includes(term))) {
    return 70
  }
  return Number.POSITIVE_INFINITY
}

export function searchAgentMentionableDocuments({
  documents,
  query,
  currentDocumentPath = '',
  contextPaths = [],
}: AgentMentionSearchInput) {
  const normalizedQuery = normalizeMentionSearchValue(query)
  const resolvedCurrentDocumentPath = resolveAgentMentionDocumentPath(
    documents,
    currentDocumentPath,
  )
  const contextOrder = new Map(contextPaths.map((path, index) => [
    resolveAgentMentionDocumentPath(documents, path),
    index,
  ]))
  return documents
    .map((document, index) => ({
      document,
      index,
      score: scoreMentionDocument(document, normalizedQuery),
    }))
    .filter((candidate) => Number.isFinite(candidate.score))
    .sort((left, right) => {
      const leftCurrent = left.document.path === resolvedCurrentDocumentPath ? 0 : 1
      const rightCurrent = right.document.path === resolvedCurrentDocumentPath ? 0 : 1
      if (leftCurrent !== rightCurrent) return leftCurrent - rightCurrent
      const leftContext = contextOrder.get(left.document.path) ?? Number.POSITIVE_INFINITY
      const rightContext = contextOrder.get(right.document.path) ?? Number.POSITIVE_INFINITY
      if (leftContext !== rightContext) return leftContext - rightContext
      if (left.score !== right.score) return left.score - right.score
      if (left.document.kind !== right.document.kind) {
        return left.document.kind === 'file' ? -1 : 1
      }
      return left.index - right.index
    })
    .map((candidate) => candidate.document)
}

export function applyAgentMentionSelection(input: {
  content: string
  mention: AgentMentionQuery
  path: string
}) {
  const nextToken = `@{${input.path}} `
  const nextContent =
    input.content.slice(0, input.mention.start) +
    nextToken +
    input.content.slice(input.mention.end)
  return {
    content: nextContent,
    caret: input.mention.start + nextToken.length,
  }
}

/**
 * The documents a turn names: those `content` mentions, matched as typed (any case, by name), then the chat's
 * documents `paths`, which name one document each. `draft.png` stays `draft.png` beside a `Draft.png`.
 */
export function resolveAgentTurnDocuments(input: {
  content: string
  paths: string[]
  documents: AgentMentionableDocument[]
}) {
  const { resolved, unresolved } = resolveAgentDocumentMentions(input)
  const documentsByPath = new Map(input.documents.map((document) => [document.path, document]))
  for (const path of input.paths) {
    const document = documentsByPath.get(resolveAgentMentionDocumentPath(input.documents, path))
    if (!document) unresolved.push(path)
    else if (!resolved.some((item) => item.path === document.path)) resolved.push(document)
  }
  return { resolved, unresolved }
}

export function resolveAgentDocumentMentions(input: {
  content: string
  documents: AgentMentionableDocument[]
}) {
  const documentsByPath = new Map(
    input.documents.map((document) => [document.path.toLowerCase(), document]),
  )
  const documentsByName = new Map<string, AgentMentionableDocument[]>()
  for (const document of input.documents) {
    const keys = [
      document.path,
      document.name,
      document.title,
    ]
    for (const key of keys) {
      const normalized = key.trim().toLowerCase()
      if (!normalized) {
        continue
      }
      const bucket = documentsByName.get(normalized)
      if (bucket) {
        bucket.push(document)
      } else {
        documentsByName.set(normalized, [document])
      }
    }
  }

  const resolved: AgentMentionableDocument[] = []
  const unresolved: string[] = []
  for (const token of extractAgentDocumentMentionTokens(input.content)) {
    const normalized = token.toLowerCase()
    const exact = documentsByPath.get(normalized)
    if (exact) {
      if (!resolved.some((item) => item.path === exact.path)) {
        resolved.push(exact)
      }
      continue
    }
    const byName = documentsByName.get(normalized) || []
    if (byName.length === 1) {
      if (!resolved.some((item) => item.path === byName[0].path)) {
        resolved.push(byName[0])
      }
      continue
    }
    unresolved.push(token)
  }

  return {
    resolved,
    unresolved,
  }
}

export function buildAgentDocumentMentionPromptContext(input: {
  activeDocumentPath?: string
  activeDocumentFormat?: WorkspaceDocumentFormat
  referencedDocuments: AgentMentionableDocument[]
  unresolvedTokens?: string[]
}) {
  const lines: string[] = []
  const activeDocumentPath = String(input.activeDocumentPath || '').trim()
  if (activeDocumentPath) {
    lines.push('Current workspace document for this turn:')
    lines.push(`- ${activeDocumentPath}`)
    const activeKit = kitFileKind(input.activeDocumentFormat, activeDocumentPath)
    if (activeKit) {
      lines.push(`This current document is ${activeKit.one} open in ${activeKit.kit.title}. ${kitToolsHint(activeKit)}`)
    } else if (isBinaryAttachmentMention(input.activeDocumentFormat, activeDocumentPath)) {
      lines.push(
        'This current document is attached to the turn. Analyze it before responding; it is implicit context even without an @ mention.',
      )
    } else {
      lines.push(
        'Read this exact path with document_read and analyze it before responding; it is implicit context even without an @ mention.',
      )
    }
    lines.push(
      'Do not ask which document the user means while this current document is available.',
    )
  }
  const referencedFiles = input.referencedDocuments.filter(
    (document) => document.kind !== 'folder' && document.path !== activeDocumentPath,
  )
  const referencedFolders = input.referencedDocuments.filter((document) => document.kind === 'folder')
  const kitFiles = referencedFiles.filter((document) => kitFileKind(document.format, document.path))
  const textFiles = referencedFiles.filter(
    (document) => !kitFiles.includes(document)
      && !isBinaryAttachmentMention(document.format, document.path),
  )
  const binaryFiles = referencedFiles.filter((document) => isBinaryAttachmentMention(document.format, document.path))
  if (textFiles.length) {
    lines.push('Referenced workspace documents in this turn:')
    for (const document of textFiles) {
      lines.push(`- ${document.path}`)
    }
    lines.push(
      'If the answer depends on one of these files, read the exact referenced path first with document_read.',
    )
    lines.push(
      'If the user wants to update one referenced document, write back to that same path with document_write instead of creating a new file.',
    )
  }
  const kinds = new Map(kitFiles.flatMap((document) => {
    const kind = kitFileKind(document.format, document.path)
    return kind ? [[kind.kit.id, kind] as const] : []
  }))
  for (const kind of kinds.values()) {
    const files = kitFiles.filter((document) => kitFileKind(document.format, document.path)?.kit.id === kind.kit.id)
    lines.push(`Referenced ${kind.many} in this turn (open them in ${kind.kit.title}):`)
    for (const document of files) {
      lines.push(`- ${document.path}`)
    }
    lines.push(kitToolsHint(kind))
  }
  if (binaryFiles.length) {
    lines.push('Referenced binary attachments in this turn (already embedded as multimodal/text parts of this turn):')
    for (const document of binaryFiles) {
      lines.push(`- ${document.path}`)
    }
    lines.push(
      'Do NOT call document_read on these binary attachments — their contents are already provided in this turn (images as vision input, pdf/pptx/docx/xlsx as extracted text blocks).',
    )
  }
  if (referencedFolders.length) {
    lines.push('Referenced workspace folders in this turn:')
    for (const folder of referencedFolders) {
      lines.push(`- ${folder.path}`)
    }
    lines.push(
      'List a referenced folder with document_list before deciding which files matter, then read the specific files you need with document_read.',
    )
  }
  if (input.unresolvedTokens?.length) {
    lines.push(
      `Unresolved @mentions: ${input.unresolvedTokens.join(', ')}. If needed, ask for a clearer file selection instead of guessing.`,
    )
  }
  return lines.join('\n')
}
