import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { checkHeadless } from '../kit-package-prebuilt.mjs'

const COMMIT = 'a'.repeat(40)
const REPOSITORY = 'KitionAI/kition-board'
const LOCK = '{"files":[]}\n'

let work: string
beforeEach(() => {
  work = fs.mkdtempSync(path.join(os.tmpdir(), 'kit-package-prebuilt-'))
})
afterEach(() => {
  fs.rmSync(work, { recursive: true, force: true })
})

/** The kit's repository (`lock`: its resources.lock.json) and a package folder of it (`packed`: the package's). */
function check({ resources, lock, packed }: { resources?: string[]; lock?: string; packed?: string }) {
  const kitJson = JSON.stringify({ id: 'kit.board', ...(resources ? { resources } : {}) })
  const repo = path.join(work, 'kition-board')
  const dir = path.join(work, 'board-linux-x64')
  fs.mkdirSync(repo)
  fs.mkdirSync(dir)
  fs.writeFileSync(path.join(repo, 'kit.json'), kitJson)
  fs.writeFileSync(path.join(dir, 'kit.json'), kitJson)
  fs.writeFileSync(path.join(dir, 'README.md'), '# Board\n')
  const manifest = {
    name: '@kition/board-linux-x64',
    version: '0.1.0',
    repository: { url: `git+https://github.com/${REPOSITORY}.git` },
    kition: { role: 'headless', platform: 'linux-x64', build: { commit: COMMIT } },
  }
  fs.writeFileSync(path.join(dir, 'package.json'), JSON.stringify(manifest))
  const elf = Buffer.alloc(64)
  elf.writeUInt32BE(0x7f454c46, 0)
  elf[4] = 2
  elf.writeUInt16LE(62, 18)
  fs.writeFileSync(path.join(dir, 'kition-board'), elf, { mode: 0o755 })
  if (lock !== undefined) fs.writeFileSync(path.join(repo, 'resources.lock.json'), lock)
  if (packed !== undefined) fs.writeFileSync(path.join(dir, 'resources.lock.json'), packed)
  return checkHeadless({ dir, kit: 'board', platform: 'linux-x64', version: '0.1.0', commit: COMMIT, repository: REPOSITORY, scope: '@kition', kitJson: path.join(repo, 'kit.json') })
}

describe('checkHeadless and the kit’s resources.lock.json', () => {
  it('accepts the package of a kit with a lock that holds the same lock, and of a kit without one', () => {
    expect(check({ resources: ['fonts/base'], lock: LOCK, packed: LOCK })).toEqual([])
    fs.rmSync(work, { recursive: true })
    fs.mkdirSync(work)
    expect(check({})).toEqual([])
  })

  it('refuses a package without the kit’s lock', () => {
    expect(check({ resources: ['fonts/base'], lock: LOCK })).toEqual([expect.stringMatching(/holds README\.md, kit\.json, kition-board, package\.json, not .*resources\.lock\.json/)])
  })

  it('refuses a package with another lock than the kit’s', () => {
    expect(check({ resources: ['fonts/base'], lock: LOCK, packed: '{}\n' })).toEqual([expect.stringMatching(/its resources\.lock\.json is not /)])
  })

  it('refuses a lock the kit does not have, and a kit that names resources without a lock', () => {
    expect(check({ packed: LOCK })).toEqual([expect.stringMatching(/holds .*resources\.lock\.json, not /)])
    fs.rmSync(work, { recursive: true })
    fs.mkdirSync(work)
    expect(check({ resources: ['fonts/base'] })).toEqual([expect.stringMatching(/has no resources\.lock\.json/)])
  })
})
