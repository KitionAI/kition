import i18next from 'i18next'
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import { UpdateDownloadProgress } from './UpdateDownloadProgress'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

afterEach(async () => {
  if (root) {
    await act(async () => { root!.unmount() })
    root = null
  }
  container?.remove()
  await i18next.changeLanguage('en-US')
})

function french(unit: string, value: number, fractionDigits: number) {
  return new Intl.NumberFormat('fr-FR', {
    style: 'unit',
    unit,
    minimumFractionDigits: fractionDigits,
    maximumFractionDigits: fractionDigits,
  }).format(value)
}

describe('UpdateDownloadProgress', () => {
  it('writes the sizes in French in a window that started in French', async () => {
    // As at a French start: the language is fr-FR before its texts load, so resolvedLanguage stays en-US.
    await i18next.changeLanguage('fr-FR')
    expect(i18next.resolvedLanguage).toBe('en-US')

    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
    const state = { phase: 'downloading' as const, percent: 25, transferred: 5 * 1024 * 1024, total: 20 * 1024 * 1024, bytesPerSecond: 2 * 1024 * 1024 }
    await act(async () => {
      root!.render(createElement(UpdateDownloadProgress, { state, label: 'progress' }))
    })

    expect(container.textContent).toContain(`${french('megabyte', 5, 1)} / ${french('megabyte', 20, 1)}`)
    expect(container.textContent).toContain(french('megabyte-per-second', 2, 1))
    expect(container.textContent).not.toContain('MB')
  })
})
