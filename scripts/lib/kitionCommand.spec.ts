import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { COMMAND_LOCK, commandProblem, fetchCommand, pinCommand, readCommandLock, writeCommandLock } from './kitionCommand.mjs'
import { integrityOf, metadataUrl, tarballUrl } from './kitNpm.mjs'
import { PLATFORMS } from './kitPackages.mjs'

const A = 'https://a.example.test/'
const B = 'https://b.example.test/'

let work: string
beforeEach(() => { work = fs.mkdtempSync(path.join(os.tmpdir(), 'kition-command-')) })
afterEach(() => { fs.rmSync(work, { recursive: true, force: true }) })

/** The npm package of the command for `platform`, as published. */
function tarball(platform: string, { name = `@kition/cli-${platform}`, version = '1.2.0', file = platform.startsWith('win32') ? 'kition.exe' : 'kition' } = {}) {
  const top = path.join(fs.mkdtempSync(path.join(work, 'stage-')), 'package')
  fs.mkdirSync(path.join(top, 'bin'), { recursive: true })
  fs.writeFileSync(path.join(top, 'package.json'), JSON.stringify({ name, version }))
  fs.writeFileSync(path.join(top, 'bin', file), `kition for ${platform}`)
  execFileSync('tar', ['-czf', 'out.tgz', 'package'], { cwd: path.dirname(top) })
  return fs.readFileSync(path.join(path.dirname(top), 'out.tgz'))
}

/** A registry at `at` with `packages`; what it does not have is HTTP 404. */
function registry(at: string, packages: Record<string, Buffer>, version = '1.2.0') {
  const routes: Record<string, () => Response> = {}
  const add = (name: string, integrity?: string) => {
    const metadata = () => new Response(JSON.stringify({ name, version, dist: { integrity } }))
    routes[metadataUrl(at, name, version)] = metadata
    routes[metadataUrl(at, name, 'latest')] = metadata
  }
  add('@kition/cli')
  for (const [platform, bytes] of Object.entries(packages)) {
    add(`@kition/cli-${platform}`, integrityOf(bytes))
    routes[tarballUrl(at, `@kition/cli-${platform}`, version)] = () => new Response(new Uint8Array(bytes))
  }
  return routes
}
const fetching = (routes: Record<string, () => Response>) => async (url: string) => routes[url]?.() ?? new Response('', { status: 404 })
const every = () => Object.fromEntries(PLATFORMS.map((platform: string) => [platform, tarball(platform)]))

describe('the kition command line Kition ships', () => {
  it('is pinned for every platform', () => {
    const pinned = readCommandLock(COMMAND_LOCK)
    expect(Object.keys(pinned.platforms)).toEqual(PLATFORMS)
  })

  it('is pinned at the version asked for, or the latest, with the size and integrity of each package', async () => {
    const packages = every()
    const { pinned } = await pinCommand(undefined, [A], { scope: '@kition', fetchImpl: fetching(registry(A, packages)) })
    expect(pinned.version).toBe('1.2.0')
    for (const platform of PLATFORMS) expect(pinned.platforms[platform]).toEqual({ integrity: integrityOf(packages[platform]), size: packages[platform].length })
    const file = path.join(work, 'cli.lock.json')
    writeCommandLock(file, pinned)
    expect(readCommandLock(file)).toEqual(pinned)
    await expect(pinCommand('1.3.0', [A], { scope: '@kition', fetchImpl: fetching(registry(A, packages)) })).rejects.toThrow(/@kition\/cli@1\.3\.0: no registry has it/)
  })

  it('is not pinned while a platform is missing', async () => {
    const { 'win32-x64': _windows, ...others } = every()
    await expect(pinCommand('1.2.0', [A], { scope: '@kition', fetchImpl: fetching(registry(A, others)) })).rejects.toThrow(/cli-win32-x64/)
    const file = path.join(work, 'cli.lock.json')
    fs.writeFileSync(file, JSON.stringify({ scope: '@kition', version: '1.2.0', platforms: { 'linux-x64': { integrity: 'sha1-x', size: 0 } } }))
    expect(() => readCommandLock(file)).toThrow(/platforms\.darwin-arm64 is not[\s\S]*linux-x64\.integrity sha1-x is not an npm integrity/)
  })

  it('is fetched from the first registry that serves the pinned bytes, and once', async () => {
    const [good, other] = [tarball('win32-x64'), tarball('win32-x64', { version: '1.2.1' })]
    const pinned = { scope: '@kition', version: '1.2.0', platforms: { 'win32-x64': { integrity: integrityOf(good), size: good.length } } }
    const folder = path.join(work, 'command')
    expect(commandProblem(folder, pinned, 'win32-x64')).toContain('fetch-kits.mjs --command')
    const routes = { ...registry(A, { 'win32-x64': other }), ...registry(B, { 'win32-x64': good }) }
    expect(await fetchCommand(pinned, 'win32-x64', folder, [A, B], fetching(routes))).toBe(B)
    expect(fs.readFileSync(path.join(folder, 'kition.exe'), 'utf8')).toBe('kition for win32-x64')
    expect(commandProblem(folder, pinned, 'win32-x64')).toBeNull()
    const newer = { ...pinned, version: '1.3.0' }
    expect(commandProblem(folder, newer, 'win32-x64')).toContain('version 1.2.0 instead of 1.3.0')
  })

  it('leaves what is there when no registry has the pinned bytes, the size differs, or the package is another', async () => {
    const good = tarball('linux-x64')
    const folder = path.join(work, 'command')
    const pin = (bytes: Buffer, size = bytes.length) => ({ scope: '@kition', version: '1.2.0', platforms: { 'linux-x64': { integrity: integrityOf(bytes), size } } })
    await fetchCommand(pin(good), 'linux-x64', folder, [A], fetching(registry(A, { 'linux-x64': good })))
    const cases: [ReturnType<typeof pin>, Buffer, RegExp][] = [
      [pin(good), tarball('linux-x64', { version: '1.2.1' }), /its tarball's integrity is/],
      [pin(good, good.length + 1), good, /the lock pins/],
    ]
    for (const wrong of [tarball('linux-x64', { name: '@kition/cli-darwin-x64' }), tarball('linux-x64', { file: 'other' })]) cases.push([pin(wrong), wrong, /the package is|holds no bin\/kition/])
    for (const [pinned, served, message] of cases) {
      await expect(fetchCommand(pinned, 'linux-x64', folder, [A], fetching(registry(A, { 'linux-x64': served })))).rejects.toThrow(message)
      expect(commandProblem(folder, pin(good), 'linux-x64')).toBeNull()
    }
  })

  it('is not fetched into a folder that holds anything else', async () => {
    const good = tarball('linux-x64')
    const pinned = { scope: '@kition', version: '1.2.0', platforms: { 'linux-x64': { integrity: integrityOf(good), size: good.length } } }
    const fetchImpl = fetching(registry(A, { 'linux-x64': good }))
    const bin = path.join(work, 'bin')
    fs.mkdirSync(bin)
    fs.writeFileSync(path.join(bin, 'kition'), 'a person built this one')
    fs.writeFileSync(path.join(bin, 'other'), 'another program')
    await expect(fetchCommand(pinned, 'linux-x64', bin, [A], fetchImpl)).rejects.toThrow(/not empty and was not made for the kition command/)
    // A stamp that is a link is not its own.
    fs.symlinkSync(path.join(work, 'stamp'), path.join(bin, '.kition-package.json'))
    fs.writeFileSync(path.join(work, 'stamp'), JSON.stringify({ platform: 'linux-x64', version: '1.0.0' }))
    await expect(fetchCommand(pinned, 'linux-x64', bin, [A], fetchImpl)).rejects.toThrow(/not empty/)
    expect(fs.readFileSync(path.join(bin, 'kition'), 'utf8')).toBe('a person built this one')
    expect(fs.readFileSync(path.join(bin, 'other'), 'utf8')).toBe('another program')
    const link = path.join(work, 'link')
    fs.symlinkSync(bin, link)
    await expect(fetchCommand(pinned, 'linux-x64', link, [A], fetchImpl)).rejects.toThrow(/is no folder/)
    fs.mkdirSync(path.join(work, 'empty'))
    await fetchCommand(pinned, 'linux-x64', path.join(work, 'empty'), [A], fetchImpl)
    expect(commandProblem(path.join(work, 'empty'), pinned, 'linux-x64')).toBeNull()
  })

  it('exchanges only its own files, and any that was changed', async () => {
    const [good, windows] = [tarball('linux-x64'), tarball('win32-x64')]
    const pin = (version: string) => ({ scope: '@kition', version, platforms: Object.fromEntries([['linux-x64', good], ['win32-x64', windows]].map(([platform, bytes]) => [platform, { integrity: integrityOf(bytes as Buffer), size: (bytes as Buffer).length }])) })
    const fetchImpl = fetching(registry(A, { 'linux-x64': good, 'win32-x64': windows }))
    const folder = path.join(work, 'command')
    const pinned = pin('1.2.0')
    await fetchCommand(pinned, 'linux-x64', folder, [A], fetchImpl)
    fs.writeFileSync(path.join(folder, 'a note.txt'), 'mine')
    fs.writeFileSync(path.join(folder, 'kition'), 'other bytes')
    expect(commandProblem(folder, pinned, 'linux-x64')).toContain('was changed since')
    await fetchCommand(pinned, 'linux-x64', folder, [A], fetchImpl)
    expect(commandProblem(folder, pinned, 'linux-x64')).toBeNull()
    // Another platform's, for which the file has another name.
    await fetchCommand(pinned, 'win32-x64', folder, [A], fetchImpl)
    expect(fs.readdirSync(folder).sort()).toEqual(['.kition-package.json', 'a note.txt', 'kition.exe'])
    expect(fs.readdirSync(work).filter((name) => name.includes('.new-'))).toEqual([])
    // Stopped after the stamp: the folder is still its own.
    fs.rmSync(path.join(folder, 'kition.exe'))
    await fetchCommand(pinned, 'win32-x64', folder, [A], fetchImpl)
    expect(commandProblem(folder, pinned, 'win32-x64')).toBeNull()
  })
})
