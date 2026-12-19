import { describe, expect, it } from 'vitest'

import { joinWorkspaceFolderPath, workspaceFolderNameProblem } from './workspaceFolderName'

describe('workspaceFolderNameProblem', () => {
  it('accepts a plain folder name, in any script', () => {
    expect(workspaceFolderNameProblem('Notes')).toBeNull()
    expect(workspaceFolderNameProblem('  My workspace  ')).toBeNull()
    expect(workspaceFolderNameProblem('我的工作区')).toBeNull()
    expect(workspaceFolderNameProblem('.hidden-not')).toBeNull()
  })

  it('refuses an empty name and what the desktop shell refuses', () => {
    expect(workspaceFolderNameProblem('')).toBe('empty')
    expect(workspaceFolderNameProblem('   ')).toBe('empty')
    for (const name of ['.', '..', 'a/b', 'a\\b', 'x:y', 'what?', 'dot.', 'CON', 'com1', 'nul.txt', 'tab\there', 'x'.repeat(256)]) {
      expect(workspaceFolderNameProblem(name), name).toBe('invalid')
    }
  })
})

describe('joinWorkspaceFolderPath', () => {
  it('joins with the separator the location uses', () => {
    expect(joinWorkspaceFolderPath('/Users/river/Documents', ' Notes ')).toBe('/Users/river/Documents/Notes')
    expect(joinWorkspaceFolderPath('/Users/river/', 'Notes')).toBe('/Users/river/Notes')
    expect(joinWorkspaceFolderPath('C:\\Users\\river', 'Notes')).toBe('C:\\Users\\river\\Notes')
  })
})
