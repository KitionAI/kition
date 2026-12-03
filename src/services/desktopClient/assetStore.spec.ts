// @vitest-environment jsdom
import { createHash } from 'node:crypto'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { clearMemoryAssets, getAsset, putAsset, sendWorkspaceCopy, servesWorkspaceCopies, sha256Hex, unpackWorkspacePackage } from './assetStore'

const PICTURE = new TextEncoder().encode('PNG picture')
const HASH = createHash('sha256').update(PICTURE).digest('hex')

function text(buffer: ArrayBuffer) {
  return new TextDecoder().decode(buffer)
}

afterEach(() => {
  delete window.kitionDesktop
  clearMemoryAssets()
})

describe('the asset store', () => {
  it('names bytes by their lowercase hex SHA-256', async () => {
    await expect(sha256Hex(PICTURE)).resolves.toBe(HASH)
  })

  it('sends the bytes to the desktop shell with the hash they must have, and reads them back', async () => {
    const PutAsset = vi.fn(async () => ({ hash: HASH }))
    const GetAsset = vi.fn(async () => ({ bytes_base64: btoa('PNG picture'), mime: 'image/png' }))
    window.kitionDesktop = { PutAsset, GetAsset }
    await expect(putAsset(PICTURE.slice().buffer, 'image/png')).resolves.toBe(HASH)
    expect(PutAsset).toHaveBeenCalledWith({ bytes_base64: btoa('PNG picture'), mime: 'image/png', hash: HASH })
    const asset = await getAsset(HASH)
    expect(GetAsset).toHaveBeenCalledWith({ hash: HASH })
    expect(asset?.mime).toBe('image/png')
    expect(text(asset!.bytes)).toBe('PNG picture')
  })

  it('refuses a store that answers another hash', async () => {
    window.kitionDesktop = { PutAsset: async () => ({ hash: '0'.repeat(64) }) }
    await expect(putAsset(PICTURE.slice().buffer, 'image/png')).rejects.toThrow(/another hash/)
  })

  it('answers null for an asset the store lacks, and never asks for a name that is no hash', async () => {
    const GetAsset = vi.fn(async () => null)
    window.kitionDesktop = { GetAsset }
    await expect(getAsset(HASH)).resolves.toBeNull()
    await expect(getAsset('../../secret')).resolves.toBeNull()
    await expect(getAsset(HASH.toUpperCase())).resolves.toBeNull()
    expect(GetAsset).toHaveBeenCalledOnce()
  })

  it('keeps assets in memory without the desktop app', async () => {
    await expect(getAsset(HASH)).resolves.toBeNull()
    await expect(putAsset(PICTURE.slice().buffer, 'image/png')).resolves.toBe(HASH)
    const asset = await getAsset(HASH)
    expect(asset?.mime).toBe('image/png')
    expect(text(asset!.bytes)).toBe('PNG picture')
  })
})

describe('packages', () => {
  it('asks the shell to pack and save a copy', async () => {
    const SendWorkspaceCopy = vi.fn(async () => ({ path: '/tmp/Report.kexample', name: 'Report.kexample', assets: 2, missing: [] }))
    window.kitionDesktop = { SendWorkspaceCopy }
    expect(servesWorkspaceCopies()).toBe(true)
    await expect(sendWorkspaceCopy({ path: 'docs/Report.kexample', kit: 'kit.example', text: false, dialogTitle: 'Send a Copy' })).resolves.toMatchObject({ assets: 2 })
    expect(SendWorkspaceCopy).toHaveBeenCalledWith({ path: 'docs/Report.kexample', kit: 'kit.example', text: false, dialog_title: 'Send a Copy' })
  })

  it('sends no copy and unpacks nothing without the desktop app', async () => {
    expect(servesWorkspaceCopies()).toBe(false)
    await expect(sendWorkspaceCopy({ path: 'a.md', kit: 'kit.example', text: true, dialogTitle: '' })).rejects.toThrow()
    await expect(unpackWorkspacePackage('a.kexample')).resolves.toEqual({ unpacked: false })
  })

  it('asks the shell to unpack a file in place', async () => {
    const UnpackWorkspacePackage = vi.fn(async () => ({ unpacked: true as const, kit: 'kit.example', assets: 3, added: 1 }))
    window.kitionDesktop = { UnpackWorkspacePackage }
    await expect(unpackWorkspacePackage('docs/a.kexample')).resolves.toEqual({ unpacked: true, kit: 'kit.example', assets: 3, added: 1 })
    expect(UnpackWorkspacePackage).toHaveBeenCalledWith({ path: 'docs/a.kexample' })
  })
})
