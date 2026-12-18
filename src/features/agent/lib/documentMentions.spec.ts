import { describe, expect, it } from 'vitest'
import type { AgentMentionableDocument } from './documentMentions'
import {
  applyAgentMentionSelection,
  buildAgentDraftWithDocumentMentions,
  buildAgentDocumentMentionPromptContext,
  buildExternalAgentPromptContext,
  extractAgentDocumentMentionTokens,
  findAgentMentionQuery,
  flattenMentionableWorkspaceDocuments,
  getUniqueAgentDocumentMentionPaths,
  parseAgentMentionSegments,
  removeAgentDocumentMention,
  resolveAgentDocumentMentions,
  searchAgentMentionableDocuments,
  stripAgentDocumentMentions,
} from './documentMentions'

describe('documentMentions', () => {
  it('flattens mentionable folders and files', () => {
    expect(flattenMentionableWorkspaceDocuments([
      {
        type: 'folder',
        path: 'Docs',
        name: 'Docs',
        children: [
          {
            type: 'file',
            path: 'Docs/Plan.md',
            name: 'Plan.md',
            format: 'markdown',
          },
          {
            type: 'file',
            path: 'Docs/Data.ktable',
            name: 'Data.ktable',
            format: 'table',
          },
        ],
      },
    ] as never)).toEqual([
      {
        kind: 'folder',
        path: 'Docs',
        name: 'Docs',
        title: 'Docs',
      },
      {
        kind: 'file',
        path: 'Docs/Plan.md',
        name: 'Plan.md',
        title: 'Plan',
        format: 'markdown',
      },
      {
        kind: 'file',
        path: 'Docs/Data.ktable',
        name: 'Data.ktable',
        title: 'Data',
        format: 'table',
      },
    ])
  })

  it('parses and resolves @{path} mentions', () => {
    expect(extractAgentDocumentMentionTokens('Read @{Docs/Plan.md} and @{Notes/Todo.md}.')).toEqual([
      'Docs/Plan.md',
      'Notes/Todo.md',
    ])

    expect(parseAgentMentionSegments('Read @{Docs/Plan.md} now.')).toEqual([
      { type: 'text', value: 'Read ' },
      { type: 'mention', raw: '@{Docs/Plan.md}', path: 'Docs/Plan.md' },
      { type: 'text', value: ' now.' },
    ])

    const resolved = resolveAgentDocumentMentions({
      content: 'Read @{Docs/Plan.md} and @{Todo}.',
      documents: [
        {
          kind: 'file',
          path: 'Docs/Plan.md',
          name: 'Plan.md',
          title: 'Plan',
          format: 'markdown',
        },
        {
          kind: 'file',
          path: 'Notes/Todo.md',
          name: 'Todo.md',
          title: 'Todo',
          format: 'markdown',
        },
      ],
    })

    expect(resolved.resolved.map((item) => item.path)).toEqual([
      'Docs/Plan.md',
      'Notes/Todo.md',
    ])
    expect(resolved.unresolved).toEqual([])
  })

  it('finds open mention queries and applies selection', () => {
    const query = findAgentMentionQuery('Compare @pla', 'Compare @pla'.length)
    expect(query).toEqual({
      query: 'pla',
      start: 8,
      end: 12,
    })

    expect(applyAgentMentionSelection({
      content: 'Compare @pla now',
      mention: query!,
      path: 'Docs/Plan.md',
    })).toEqual({
      content: 'Compare @{Docs/Plan.md}  now',
      caret: 24,
    })
  })

  it('keeps mention search open for document names containing spaces', () => {
    expect(findAgentMentionQuery('Compare @project intro', 'Compare @project intro'.length)).toEqual({
      query: 'project intro',
      start: 8,
      end: 22,
    })
  })

  it('searches the full document set and ranks current and exact title matches first', () => {
    const documents: AgentMentionableDocument[] = [
      { kind: 'file', path: 'Archive/Project notes.md', name: 'Project notes.md', title: 'Project notes', format: 'markdown' },
      { kind: 'file', path: 'Agent/Project intro.md', name: 'Project intro.md', title: 'Project intro', format: 'markdown' },
      { kind: 'folder', path: 'Projects', name: 'Projects', title: 'Projects' },
    ]
    expect(searchAgentMentionableDocuments({
      documents,
      query: 'project intro',
      currentDocumentPath: 'Agent/Project intro.md',
    }).map((document) => document.path)).toEqual([
      'Agent/Project intro.md',
    ])
    expect(searchAgentMentionableDocuments({
      documents,
      query: 'project',
      currentDocumentPath: 'Agent/Project intro.md',
      contextPaths: ['Archive/Project notes.md'],
    }).map((document) => document.path)).toEqual([
      'Agent/Project intro.md',
      'Archive/Project notes.md',
      'Projects',
    ])
  })

  it('ranks the active tab first when its path uses equivalent separators and casing', () => {
    const documents: AgentMentionableDocument[] = [
      { kind: 'file', path: 'Docs/Other.md', name: 'Other.md', title: 'Other', format: 'markdown' },
      { kind: 'file', path: 'Docs/Current.md', name: 'Current.md', title: 'Current', format: 'markdown' },
      { kind: 'file', path: 'Docs/Recent.md', name: 'Recent.md', title: 'Recent', format: 'markdown' },
    ]

    expect(searchAgentMentionableDocuments({
      documents,
      query: '',
      currentDocumentPath: 'docs\\current.md',
      contextPaths: ['Docs/Recent.md'],
    }).map((document) => document.path)).toEqual([
      'Docs/Current.md',
      'Docs/Recent.md',
      'Docs/Other.md',
    ])
  })

  it('prefers an exact active path when case-folded paths are ambiguous', () => {
    const documents: AgentMentionableDocument[] = [
      { kind: 'file', path: 'Docs/current.md', name: 'current.md', title: 'lowercase', format: 'markdown' },
      { kind: 'file', path: 'Docs/Current.md', name: 'Current.md', title: 'Current', format: 'markdown' },
    ]

    expect(searchAgentMentionableDocuments({
      documents,
      query: '',
      currentDocumentPath: 'Docs/Current.md',
    }).map((document) => document.path)).toEqual([
      'Docs/Current.md',
      'Docs/current.md',
    ])
  })

  it('does not collapse compatibility characters when identifying the active path', () => {
    const documents: AgentMentionableDocument[] = [
      { kind: 'file', path: 'Docs/1.md', name: '1.md', title: 'One', format: 'markdown' },
      { kind: 'file', path: 'Docs/①.md', name: '①.md', title: 'Circled one', format: 'markdown' },
    ]

    expect(searchAgentMentionableDocuments({
      documents,
      query: '',
      currentDocumentPath: 'Docs/①.md',
    }).map((document) => document.path)).toEqual([
      'Docs/①.md',
      'Docs/1.md',
    ])
  })

  it('stores document mentions separately from visible composer text', () => {
    const draft = buildAgentDraftWithDocumentMentions('Analyze this file', [
      'Getting Started/Guides/Product Content/Product Content Studio.ktable',
      'Notes/Todo.md',
    ])

    expect(stripAgentDocumentMentions(draft)).toBe('Analyze this file')
    expect(getUniqueAgentDocumentMentionPaths(draft)).toEqual([
      'Getting Started/Guides/Product Content/Product Content Studio.ktable',
      'Notes/Todo.md',
    ])
    expect(removeAgentDocumentMention(draft, 'Notes/Todo.md')).toBe(
      'Analyze this file\n@{Getting Started/Guides/Product Content/Product Content Studio.ktable}',
    )
  })

  it('preserves user-authored trailing newlines while removing a trailing mention line', () => {
    expect(stripAgentDocumentMentions('First line\n')).toBe('First line\n')
    expect(stripAgentDocumentMentions('First line\n@{Docs/Plan.md}')).toBe('First line')
    expect(stripAgentDocumentMentions('First line\n\n@{Docs/Plan.md}')).toBe('First line\n')
  })

  it('builds explicit prompt context for referenced docs', () => {
    expect(buildAgentDocumentMentionPromptContext({
      referencedDocuments: [
        {
          kind: 'file',
          path: 'Docs/Plan.txt',
          name: 'Plan.txt',
          title: 'Plan',
          format: 'text',
        },
      ],
      unresolvedTokens: ['Unknown'],
    })).toContain('Referenced workspace documents in this turn:')
    // A note is read as text and changed only through the Note kit.
    const notes = buildAgentDocumentMentionPromptContext({
      referencedDocuments: [{ kind: 'file', path: 'Docs/Plan.md', name: 'Plan.md', title: 'Plan', format: 'markdown' }],
    })
    expect(notes).toContain('Referenced notes in this turn (open them in Note):')
    expect(notes).toContain('Read it with document_read and change it with note_commands and note_run; never with document_write or apply_patch.')
  })

  it('requires analysis of the current document without an explicit mention', () => {
    const context = buildAgentDocumentMentionPromptContext({
      activeDocumentPath: 'Docs/Current.txt',
      activeDocumentFormat: 'text',
      referencedDocuments: [],
    })

    expect(context).toContain('Current workspace document for this turn:')
    expect(context).toContain('Docs/Current.txt')
    expect(context).toContain('Read this exact path with document_read and analyze it before responding')
    expect(context).toContain('Do not ask which document the user means')
    const note = buildAgentDocumentMentionPromptContext({ activeDocumentPath: 'Docs/Current.md', activeDocumentFormat: 'markdown', referencedDocuments: [] })
    expect(note).toContain('This current document is a note open in Note. Read it with document_read and change it with note_commands and note_run')
    expect(note).toContain('Do not ask which document the user means')
  })

  it('points the agent at each kit\'s own tools for its files', () => {
    const active = buildAgentDocumentMentionPromptContext({
      activeDocumentPath: 'Art/Logo.kvector',
      activeDocumentFormat: 'vector',
      referencedDocuments: [],
    })
    expect(active).toContain('a vector drawing open in Vector')
    expect(active).toContain('vector_inspect')
    expect(active).not.toContain('photo_inspect')

    const mentioned = buildAgentDocumentMentionPromptContext({
      referencedDocuments: [
        { kind: 'file', path: 'Motion/Intro.kmotion', name: 'Intro.kmotion', title: 'Intro' },
        { kind: 'file', path: 'Print/Flyer.klayout', name: 'Flyer.klayout', title: 'Flyer' },
      ],
    })
    expect(mentioned).toContain('Referenced motion graphics projects in this turn (open them in Motion)')
    expect(mentioned).toContain('motion_run')
    expect(mentioned).toContain('Referenced page layouts in this turn (open them in Layout)')
    expect(mentioned).toContain('layout_commands')
    expect(mentioned).not.toContain('Referenced workspace documents in this turn')
  })

  it('points the agent at the Photo tools for an open or mentioned layered image', () => {
    const active = buildAgentDocumentMentionPromptContext({
      activeDocumentPath: 'Art/Cover.psd',
      activeDocumentFormat: 'photo',
      referencedDocuments: [],
    })
    expect(active).toContain('layered image open in Photo')
    expect(active).toContain('photo_inspect')
    expect(active).not.toContain('Read this exact path with document_read')

    const mentioned = buildAgentDocumentMentionPromptContext({
      referencedDocuments: [{ kind: 'file', path: 'Art/Poster.psb', name: 'Poster.psb', title: 'Poster' }],
    })
    expect(mentioned).toContain('Referenced layered images in this turn')
    expect(mentioned).toContain('- Art/Poster.psb')
    expect(mentioned).not.toContain('Referenced workspace documents in this turn')
  })

  it('builds a folders block instructing document_list for referenced folders', () => {
    const context = buildAgentDocumentMentionPromptContext({
      referencedDocuments: [
        {
          kind: 'folder',
          path: 'Docs',
          name: 'Docs',
          title: 'Docs',
        },
      ],
    })
    expect(context).toContain('Referenced workspace folders in this turn:')
    expect(context).toContain('- Docs')
    expect(context).toContain('document_list')
  })

  describe('for an agent on this computer', () => {
    it('sends it to the Doc tools for an open Word document and never says it is attached', () => {
      const context = buildExternalAgentPromptContext({
        activeDocumentPath: 'Getting Started/Examples/Quarterly report.docx',
        activeDocumentFormat: 'docx',
        referencedDocuments: [],
      })
      expect(context).toContain('Current document: Getting Started/Examples/Quarterly report.docx')
      expect(context).toContain('doc_inspect')
      expect(context).toContain('doc_run')
      expect(context).toContain('Never unzip')
      expect(context).not.toContain('attached')
      expect(context).toContain('do not ask which document')
    })

    it('names each mentioned file with its own kit\'s tools, and attaches only images', () => {
      const context = buildExternalAgentPromptContext({
        activeDocumentPath: '',
        referencedDocuments: [
          { kind: 'file', path: 'money/Budget.xlsx', name: 'Budget.xlsx', title: 'Budget', format: 'xlsx' },
          { kind: 'file', path: 'art/Cover.png', name: 'Cover.png', title: 'Cover', format: 'image' },
          { kind: 'file', path: 'data/rows.csv', name: 'rows.csv', title: 'rows', format: 'csv' },
          { kind: 'folder', path: 'Docs', name: 'Docs', title: 'Docs' },
        ],
      })
      expect(context).toContain('- money/Budget.xlsx: ')
      expect(context).toContain('sheet_run')
      expect(context).toContain('- art/Cover.png: an image, attached to this message as a picture.')
      expect(context).toContain('- data/rows.csv: a file you read with your own tools.')
      expect(context).toContain('Folders the user mentions:\n- Docs')
      expect(context).not.toContain('document_read')
    })
  })
})
