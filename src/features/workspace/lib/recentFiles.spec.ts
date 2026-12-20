import { afterEach, describe, expect, it } from 'vitest'
import { readRecentFiles, recentWorkspaceFiles, rememberRecentFile } from './recentFiles'

afterEach(() => window.localStorage.clear())

describe('recent files', () => {
  it('keeps the files opened last in each workspace, newest first, without repeats, ten at most', () => {
    rememberRecentFile('/w/a', 'Notes/Plan.md')
    rememberRecentFile('/w/a', 'Budget.xlsx')
    rememberRecentFile('/w/b', 'Other.md')
    expect(rememberRecentFile('/w/a', 'Notes/Plan.md')).toEqual(['Notes/Plan.md', 'Budget.xlsx'])
    expect(readRecentFiles('/w/b')).toEqual(['Other.md'])
    for (let index = 0; index < 12; index += 1) rememberRecentFile('/w/a', `File ${index}.md`)
    expect(readRecentFiles('/w/a')).toHaveLength(10)
    expect(readRecentFiles('/w/a')[0]).toBe('File 11.md')
  })

  it('remembers nothing without a workspace, and reads a damaged store as empty', () => {
    expect(rememberRecentFile('', 'Plan.md')).toEqual([])
    window.localStorage.setItem('kition.document.recent-files.v1', '{not json')
    expect(readRecentFiles('/w/a')).toEqual([])
  })

  it('lists only the files still in the workspace, with their names and folders', () => {
    const files = [
      { type: 'file', path: 'Notes/Plan.md', name: 'Plan.md' },
      { type: 'file', path: 'Budget.xlsx', name: 'Budget.xlsx' },
      { type: 'folder', path: 'Notes', name: 'Notes' },
    ]
    expect(recentWorkspaceFiles(['Gone.md', 'Notes/Plan.md', 'Notes', 'Budget.xlsx'], files)).toEqual([
      { path: 'Notes/Plan.md', name: 'Plan.md', folder: 'Notes' },
      { path: 'Budget.xlsx', name: 'Budget.xlsx', folder: '' },
    ])
    expect(recentWorkspaceFiles(['Notes/Plan.md', 'Budget.xlsx'], files, 1)).toHaveLength(1)
  })
})
