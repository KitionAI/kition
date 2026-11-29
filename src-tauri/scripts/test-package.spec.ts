import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'

import { isUpdaterFile, stageTestPackage, testAssetName, testPackageNotes, testPackageTag } from './test-package.mjs'

const SHA = '0123456789abcdef0123456789abcdef01234567'
const cleanupPaths: string[] = []

afterEach(async () => {
  await Promise.all(cleanupPaths.splice(0).map((entry) => fs.rm(entry, { recursive: true, force: true })))
})

async function scratch() {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'kition-test-package-'))
  cleanupPaths.push(root)
  return root
}

async function artifact(root: string, folder: string, name: string) {
  await fs.mkdir(path.join(root, folder), { recursive: true })
  await fs.writeFile(path.join(root, folder, name), name)
}

describe('test packages', () => {
  it('tags a test build test-<yyyymmdd>-<sha7>, never like a release', () => {
    expect(testPackageTag(SHA, new Date('2026-11-29T23:59:00Z'))).toBe('test-20261129-0123456')
    expect(testPackageTag(SHA, new Date('2026-11-29T23:59:00Z'))).not.toMatch(/^v\d/)
    expect(() => testPackageTag('0123456')).toThrow('not a full commit sha')
    expect(() => testPackageTag(SHA, new Date('nonsense'))).toThrow('not a date')
  })

  it('names what an installed Kition updater reads or installs', () => {
    expect(['latest.json', 'Kition-0.2.0-linux-x64.AppImage.sig', 'Kition-0.2.0-macos-arm64.app.tar.gz'].every(isUpdaterFile)).toBe(true)
    expect(['Kition-0.2.0-macos-arm64.dmg', 'Kition-0.2.0-windows-x64-setup.exe', 'Kition-0.2.0-linux-x64.AppImage'].some(isUpdaterFile)).toBe(false)
  })

  it('names each installer after the test build, and refuses anything else', () => {
    expect(testAssetName('Kition-0.2.0-macos-arm64.dmg', 'test-20261129-0123456')).toBe('Kition-0.2.0-test-20261129-0123456-macos-arm64.dmg')
    expect(testAssetName('Kition-0.2.0-windows-x64-setup.exe', 'test-20261129-0123456')).toBe('Kition-0.2.0-test-20261129-0123456-windows-x64-setup.exe')
    expect(() => testAssetName('Kition-0.2.0-macos-arm64.dmg', 'v0.2.0')).toThrow('not a test build tag')
    expect(() => testAssetName('notes.txt', 'test-20261129-0123456')).toThrow('not a Kition installer')
  })

  it('stages the installers of every target under their test names', async () => {
    const root = await scratch()
    await artifact(root, 'artifacts/kition-test-darwin-arm64', 'Kition-0.2.0-macos-arm64.dmg')
    await artifact(root, 'artifacts/kition-test-linux-x64', 'Kition-0.2.0-linux-x64.AppImage')
    const names = await stageTestPackage({ artifacts: path.join(root, 'artifacts'), out: path.join(root, 'out'), tag: 'test-20261129-0123456' })
    expect(names).toEqual(['Kition-0.2.0-test-20261129-0123456-linux-x64.AppImage', 'Kition-0.2.0-test-20261129-0123456-macos-arm64.dmg'])
    expect((await fs.readdir(path.join(root, 'out'))).sort()).toEqual(names)
  })

  it('refuses a build with an update manifest, signature or update archive, and stages nothing', async () => {
    for (const name of ['latest.json', 'Kition-0.2.0-linux-x64.AppImage.sig', 'Kition-0.2.0-macos-arm64.app.tar.gz']) {
      const root = await scratch()
      await artifact(root, 'artifacts/kition-test-linux-x64', 'Kition-0.2.0-linux-x64.AppImage')
      await artifact(root, 'artifacts/kition-test-other', name)
      await expect(stageTestPackage({ artifacts: path.join(root, 'artifacts'), out: path.join(root, 'out'), tag: 'test-20261129-0123456' })).rejects.toThrow(`holds nothing an updater reads, but the build has ${name}`)
      await expect(fs.stat(path.join(root, 'out'))).rejects.toThrow()
    }
  })

  it('refuses an empty build', async () => {
    const root = await scratch()
    await fs.mkdir(path.join(root, 'artifacts'))
    await expect(stageTestPackage({ artifacts: path.join(root, 'artifacts'), out: path.join(root, 'out'), tag: 'test-20261129-0123456' })).rejects.toThrow('no installers')
  })

  it('writes notes that say it is a test build no updater offers', () => {
    const notes = testPackageNotes({ tag: 'test-20261129-0123456', sha: SHA, ref: 'main', kitsLock: 'kits/kits.lock.json', signedMacos: true, runUrl: 'https://github.com/KitionAI/kition/actions/runs/1' })
    expect(notes.startsWith('**Test build. Not a release, and not for general use.**')).toBe(true)
    expect(notes).toContain(`\`main\` at ${SHA}`)
    expect(notes).toContain('No installed Kition is offered this build as an update')
    expect(notes).toContain('`kits/kits.lock.json`')
    expect(notes).toContain('Built by https://github.com/KitionAI/kition/actions/runs/1.')
    expect(testPackageNotes({ tag: 'test-20261129-0123456', sha: SHA, ref: 'main', kitsLock: 'kits/kits.lock.json', signedMacos: false })).toContain('macOS: unsigned')
  })
})
