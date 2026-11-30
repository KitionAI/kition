import { describe, expect, it } from 'vitest'

import { appLocationPathname, leaveAppView, normalizeAppPathname, parseAppLocation, resolveSettingsSection } from './appLocation'

describe('resolveSettingsSection', () => {
  it('answers the section a link names', () => {
    expect(resolveSettingsSection('models')).toBe('models')
    expect(resolveSettingsSection('runtime')).toBe('runtime')
    expect(resolveSettingsSection('developer')).toBe('developer')
  })

  it('falls back to general for unknown or non-string sections', () => {
    expect(resolveSettingsSection('missing')).toBe('general')
    expect(resolveSettingsSection(null)).toBe('general')
  })
})

describe('normalizeAppPathname', () => {
  it('keeps the served routes and returns removed ones to the documents workspace', () => {
    expect(normalizeAppPathname('/')).toBe('/documents')
    expect(normalizeAppPathname('/workflow/new')).toBe('/documents')
    expect(normalizeAppPathname('/settings')).toBe('/settings')
    expect(normalizeAppPathname('/writing/wechat_article')).toBe('/documents')
    expect(normalizeAppPathname('/image')).toBe('/documents')
  })
})

describe('parseAppLocation', () => {
  it('reads the settings section from the query', () => {
    expect(parseAppLocation({ pathname: '/settings', search: '?section=models', state: null }))
      .toEqual({ view: 'settings', section: 'models' })
    expect(parseAppLocation({ pathname: '/settings', search: '', state: null }))
      .toEqual({ view: 'settings', section: 'general' })
  })

  it('sends unknown and root paths to the documents workspace', () => {
    expect(parseAppLocation({ pathname: '/', search: '', state: null })).toEqual({ view: 'documents' })
    expect(parseAppLocation({ pathname: '/image', search: '?section=models', state: null })).toEqual({ view: 'documents' })
    expect(parseAppLocation({ pathname: '/scenario', search: '', state: null })).toEqual({ view: 'documents' })
  })
})

describe('appLocationPathname', () => {
  it('round-trips each view', () => {
    for (const pathname of ['/documents', '/settings']) {
      expect(appLocationPathname(parseAppLocation({ pathname, search: '', state: null }))).toBe(pathname)
    }
  })
})

describe('leaveAppView', () => {
  it('returns to the documents workspace only when the URL names that view', () => {
    window.history.replaceState({ keep: true }, '', '/settings?section=models')
    leaveAppView('documents')
    expect(window.location.pathname).toBe('/settings')
    leaveAppView('settings')
    expect(window.location.pathname).toBe('/documents')
    expect(window.history.state).toEqual({ keep: true })
  })
})
