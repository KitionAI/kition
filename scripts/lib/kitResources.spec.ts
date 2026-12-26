import { execFileSync, spawnSync } from 'node:child_process'
import crypto from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { tarballUrl } from './kitNpm.mjs'
import { installKitResources, kitResourceProblems } from './kitResources.mjs'

const A = 'https://a.example.test/'
const B = 'https://b.example.test/'
const NAME = '@kition/resource-fonts-face'

type Listed = { path: string; text: string; install?: 'kit' | 'use' }
const sha = (text: string) => crypto.createHash('sha256').update(text).digest('hex')
const named = (text: string) => `fonts/${sha(text)}.ttf`

let work: string
let kits: string
beforeEach(() => {
  work = fs.mkdtempSync(path.join(os.tmpdir(), 'kit-resources-'))
  kits = path.join(work, 'kits')
})
afterEach(() => fs.rmSync(work, { recursive: true, force: true }))

function kit(name: string, files: Listed[]) {
  const folder = path.join(kits, `${name}-ui`)
  fs.mkdirSync(folder, { recursive: true })
  const lock = { format: 1, files: files.map(({ path, text, install = 'kit' }) => ({ path, sha256: sha(text), size: text.length, install, from: `${NAME}@1.0.0` })) }
  fs.writeFileSync(path.join(folder, 'resources.lock.json'), JSON.stringify(lock))
  return folder
}

/** The npm package of `files`, each at its path. */
function tarball(files: Record<string, string>) {
  const folder = fs.mkdtempSync(path.join(work, 'pack-'))
  for (const [file, text] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(folder, 'package', file)), { recursive: true })
    fs.writeFileSync(path.join(folder, 'package', file), text)
  }
  return execFileSync('tar', ['-czf', '-', '-C', folder, 'package'])
}

const nothing = async () => {
  throw new Error('nothing is downloaded')
}

describe('the files the kits share, in the app', () => {
  it('is only compared by --check --resources: nothing there is removed', () => {
    fs.mkdirSync(path.join(kits, 'resources/fonts'), { recursive: true })
    const own = path.join(kits, 'resources/fonts/own.ttf')
    fs.writeFileSync(own, 'a file of the person')
    const script = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'fetch-kits.mjs')
    const { status } = spawnSync(process.execPath, [script, '--check', '--resources', '--kits-dir', kits])
    expect(status).toBe(kitResourceProblems(kits).length ? 1 : 0)
    expect(fs.readFileSync(own, 'utf8')).toBe('a file of the person')
  })

  it('says which kit names resources and brings no list of them', () => {
    const manifest = (name: string, resources: unknown) => {
      fs.mkdirSync(path.join(kits, `${name}-ui`), { recursive: true })
      fs.writeFileSync(path.join(kits, `${name}-ui`, 'kit.json'), JSON.stringify({ name, resources }))
    }
    kit('listed', [])
    manifest('listed', { kit: ['fonts/face'] })
    manifest('plain', undefined)
    manifest('empty', { kit: [], use: [] })
    manifest('bare', { use: ['fonts/face'] })
    expect(kitResourceProblems(kits)).toEqual(['bare-ui names resources in kit.json and has no resources.lock.json'])
  })

  it('ships what the kits are installed with once, from the first registry that has it as listed', async () => {
    kit('note', [
      { path: 'fonts/face/a.ttf', text: 'face a' },
      { path: 'fonts/face/rare.ttf', text: 'rare', install: 'use' },
    ])
    kit('slide', [
      { path: 'fonts/face/a.ttf', text: 'face a' },
      { path: 'fonts/face/b.ttf', text: 'face b' },
    ])
    fs.mkdirSync(path.join(kits, 'old-ui'))
    fs.mkdirSync(path.join(kits, 'resources/fonts'), { recursive: true })
    fs.writeFileSync(path.join(kits, 'resources', named('of an older version')), 'of an older version')
    const problems = kitResourceProblems(kits)
    expect(problems).toHaveLength(2)
    expect(problems[0]).toContain('fonts/face/a.ttf of note-ui, slide-ui is missing')

    const asked: string[] = []
    const served: Record<string, Buffer> = {
      [tarballUrl(A, NAME, '1.0.0')]: tarball({ 'fonts/face/a.ttf': 'face a', 'fonts/face/b.ttf': 'another' }),
      [tarballUrl(B, NAME, '1.0.0')]: tarball({ 'fonts/face/a.ttf': 'face a', 'fonts/face/b.ttf': 'face b', 'fonts/face/rare.ttf': 'rare' }),
    }
    const fetchImpl = async (url: string) => {
      asked.push(url)
      return new Response(new Uint8Array(served[url]))
    }
    const done = await installKitResources(kits, [A, B], fetchImpl)
    expect(done).toEqual({ brought: [named('face a'), named('face b')].sort(), removed: [named('of an older version')] })
    expect(asked).toEqual([tarballUrl(A, NAME, '1.0.0'), tarballUrl(B, NAME, '1.0.0')])
    expect(fs.readdirSync(path.join(kits, 'resources'))).toEqual(['fonts'])
    expect(fs.readdirSync(path.join(kits, 'resources/fonts')).map((name) => `fonts/${name}`).sort()).toEqual(done.brought)
    expect(kitResourceProblems(kits)).toEqual([])
    expect(await installKitResources(kits, [], nothing)).toEqual({ brought: [], removed: [] })
  })

  it("takes a local build's own copies", async () => {
    const note = kit('note', [{ path: 'fonts/face/a.ttf', text: 'face a' }])
    fs.mkdirSync(path.join(note, 'resources/fonts'), { recursive: true })
    fs.writeFileSync(path.join(note, 'resources', named('face a')), 'face a')
    await installKitResources(kits, [], nothing)
    expect(fs.readFileSync(path.join(kits, 'resources', named('face a')), 'utf8')).toBe('face a')
  })

  it('says which package no registry has, and refuses a list it does not read', async () => {
    kit('note', [{ path: 'fonts/face/a.ttf', text: 'face a' }])
    const missing = async () => new Response('', { status: 404 })
    await expect(installKitResources(kits, [A, B], missing)).rejects.toThrow(`${NAME}@1.0.0: no registry has it`)
    kit('note', [{ path: '../a.ttf', text: 'face a' }])
    expect(() => kitResourceProblems(kits)).toThrow('does not read')
  })
})
