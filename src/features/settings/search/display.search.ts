import type { SettingsPageSearch } from './searchTypes'

export const displaySearch: SettingsPageSearch = {
  page: 'display',
  title: 'sections.display.label',
  description: 'display.paneDescription',
  keywords: 'search.keywords.display',
  rows: [
    { row: 'general.theme', title: 'display.theme', description: 'display.themeDescription', keywords: 'search.keywords.theme' },
    { row: 'display.zoomLevel', title: 'display.uiZoom', description: 'display.uiZoomDescription', keywords: 'search.keywords.zoom' },
    { row: 'display.density', title: 'display.uiDensity', description: 'display.uiDensityDescription' },
    { row: 'display.reduceMotion', title: 'display.reduceMotion', description: 'display.reduceMotionDescription', keywords: 'search.keywords.reduceMotion' },
    { row: 'display.showDocumentToolbar', title: 'display.showDocumentToolbar', description: 'display.showDocumentToolbarDescription' },
    { row: 'display.codeFontFamily', title: 'display.codeFont', keywords: 'search.keywords.codeFont' },
    { row: 'display.codeFontSize', title: 'display.codeFontSize', description: 'display.codeFontSizeDescription', keywords: 'search.keywords.codeFont' },
    { row: 'display.agentTimelineLineHeight', title: 'display.agentTimelineLineHeight' },
  ],
}
