import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'

import { useWorkspaceTreeState, type UseWorkspaceTreeStateResult } from './useWorkspaceTreeState'

let container: HTMLDivElement
let root: Root | null = null
let treeState: UseWorkspaceTreeStateResult | null = null

function TreeStateProbe() {
  treeState = useWorkspaceTreeState()
  return null
}

function mountTreeState() {
  act(() => {
    root = createRoot(container)
    root.render(createElement(TreeStateProbe))
  })
  return treeState!
}

function loadTree(state: UseWorkspaceTreeStateResult) {
  act(() => {
    state.setRootPath('/Users/alice/workspace')
    state.setTreeItems([
      {
        type: 'folder',
        path: 'Articles',
        name: 'Articles',
        children: [
          {
            type: 'folder',
            path: 'Articles/Drafts',
            name: 'Drafts',
            children: [
              { type: 'file', path: 'Articles/Drafts/post.md', name: 'post.md', format: 'markdown' },
            ],
          },
        ],
      },
      { type: 'file', path: 'Data.ktable', name: 'Data.ktable', format: 'table' },
    ])
  })
}

beforeEach(() => {
  window.localStorage.clear()
  container = document.createElement('div')
  document.body.appendChild(container)
  treeState = null
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  treeState = null
  container.remove()
  window.localStorage.clear()
})

describe('useWorkspaceTreeState folder expansion', () => {
  it('starts every folder collapsed when a workspace is first opened', () => {
    const state = mountTreeState()
    loadTree(state)

    expect(treeState?.expandedPaths).toEqual(new Set())
  })

  it('persists only folders the user explicitly expands', () => {
    const state = mountTreeState()
    loadTree(state)

    act(() => treeState?.toggleFolder('Articles'))
    expect(treeState?.expandedPaths).toEqual(new Set(['Articles']))

    act(() => root?.unmount())
    root = null
    treeState = null

    const restored = mountTreeState()
    loadTree(restored)
    expect(treeState?.expandedPaths).toEqual(new Set(['Articles']))
  })


  it('opens every folder at once and closes them again, and remembers both', () => {
    loadTree(mountTreeState())
    expect(treeState).toMatchObject({ hasFolders: true, foldersOpen: false })

    act(() => { expect(treeState!.expandAllFolders()).toBe(true) })
    expect(treeState!.expandedPaths).toEqual(new Set(['Articles', 'Articles/Drafts']))
    expect(treeState!.foldersOpen).toBe(true)

    const reopen = () => {
      act(() => root?.unmount())
      loadTree(mountTreeState())
    }
    reopen()
    expect(treeState!.expandedPaths).toEqual(new Set(['Articles', 'Articles/Drafts']))

    act(() => treeState!.collapseAllFolders())
    reopen()
    expect(treeState!.expandedPaths).toEqual(new Set())
  })

  it('has nothing to close while the only open folder is inside a closed one', () => {
    loadTree(mountTreeState())
    act(() => treeState!.expandFolders(['Articles/Drafts']))
    expect(treeState!.foldersOpen).toBe(false)
  })

  it('opens the folders a workspace reload names', () => {
    const state = mountTreeState()
    loadTree(state)
    expect(treeState!.expandedPaths.has('Articles')).toBe(false)

    act(() => {
      window.dispatchEvent(new CustomEvent('kition:workspace-reload', {
        detail: { expandFolders: ['Articles', 'Articles/Drafts'] },
      }))
    })

    expect(treeState!.expandedPaths.has('Articles')).toBe(true)
    expect(treeState!.expandedPaths.has('Articles/Drafts')).toBe(true)
  })

  it('leaves folders as they are on a reload that names none', () => {
    const state = mountTreeState()
    loadTree(state)

    act(() => {
      window.dispatchEvent(new CustomEvent('kition:workspace-reload', { detail: { treeOnly: true } }))
      window.dispatchEvent(new Event('kition:workspace-reload'))
    })

    expect(treeState!.expandedPaths.size).toBe(0)
  })
})
