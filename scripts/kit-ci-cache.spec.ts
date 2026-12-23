import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { chmod, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'
import { parse } from 'yaml'

// The shell of kit-ci.yml that keeps the Rust caches and the runner's disk within bounds, taken out
// of the YAML files and run here as a runner runs it.

interface Step { name?: string; uses?: string; run?: string; if?: string; with?: Record<string, string> }

const read = (path: string) => parse(readFileSync(resolve(__dirname, '..', path), 'utf8'))
const jobs: Record<string, { steps?: Step[] }> = read('.github/workflows/kit-ci.yml').jobs
const drop: Step = read('.github/actions/drop-old-sdk-builds/action.yml').runs.steps[0]

const roots: string[] = []
afterEach(async () => {
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })))
})

async function temporary() {
  const root = await mkdtemp(join(tmpdir(), 'kit-ci-cache-'))
  roots.push(root)
  return root
}

const SDK_CRATES = ['kition-kit', 'kition-kdm']
const pin = (digit: string) => digit.repeat(40)

const lock = (commit: string) => `version = 4

[[package]]
name = "kition-music"
version = "0.1.0"

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
${SDK_CRATES.map((crate) => `
[[package]]
name = "${crate}"
version = "0.1.0"
source = "git+https://github.com/KitionAI/kition-sdk?rev=${commit}#${commit}"
`).join('')}`

/** One build of a crate, as cargo lays it out: its dep-info names the checkout it was compiled from. */
async function unit(kit: string, profile: string, crate: string, hash: string, commit?: string) {
  const out = join(kit, 'target', profile, 'build', crate, hash, 'out')
  await mkdir(out, { recursive: true })
  const source = commit
    ? `/home/runner/.cargo/git/checkouts/kition-sdk-bd8a3a050133c127/${commit.slice(0, 7)}/crates/${crate}/src/lib.rs`
    : `/home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/${crate}-1.0.0/src/lib.rs`
  await writeFile(join(out, `${crate}-${hash}.d`), `${out}/lib${crate}-${hash}.rlib: ${source}\n`)
}

const has = (kit: string, profile: string, crate: string, hash: string) =>
  existsSync(join(kit, 'target', profile, 'build', crate, hash))

function dropOldBuilds(kit: string) {
  const result = spawnSync('bash', ['--noprofile', '--norc', '-e', '-o', 'pipefail', '-c', drop.run!], {
    cwd: kit, encoding: 'utf8', env: { ...process.env, RUNNER_TEMP: kit },
  })
  expect(result.stderr).toBe('')
  expect(result.status).toBe(0)
  return result.stdout
}

describe('the Rust caches of kit-ci.yml', () => {
  const profiles = ['debug', 'wasm32-unknown-unknown/release']

  it('keep one build of the SDK however often its pin changes, and every build of other crates', async () => {
    const kit = await temporary()
    for (const profile of profiles) await unit(kit, profile, 'serde', 'aaaa')
    for (const digit of ['1', '2', '3', '4']) {
      await writeFile(join(kit, 'Cargo.lock'), lock(pin(digit)))
      expect(dropOldBuilds(kit)).toMatch(/^target\/: \d+ MB restored, \d+ MB kept$/m)
      for (const profile of profiles) {
        for (const crate of SDK_CRATES) {
          await unit(kit, profile, crate, digit.repeat(4), pin(digit))
          const kept = ['1', '2', '3', '4'].filter((other) => has(kit, profile, crate, other.repeat(4)))
          expect(kept).toEqual([digit])
        }
        expect(has(kit, profile, 'serde', 'aaaa')).toBe(true)
      }
    }
  })

  it('keep the SDK\'s builds when Cargo.lock changed and its pin did not', async () => {
    const kit = await temporary()
    await writeFile(join(kit, 'Cargo.lock'), `${lock(pin('2'))}\n[[package]]\nname = "libm"\nversion = "0.2.0"\n`)
    await unit(kit, 'debug', 'kition-kit', 'bbbb', pin('2'))
    await unit(kit, 'debug', 'kition-kit', 'cccc', pin('1'))
    // A build that does not say what it was compiled from is not kept on trust.
    await mkdir(join(kit, 'target/debug/build/kition-kdm/dddd/out'), { recursive: true })
    dropOldBuilds(kit)
    expect(has(kit, 'debug', 'kition-kit', 'bbbb')).toBe(true)
    expect(has(kit, 'debug', 'kition-kit', 'cccc')).toBe(false)
    expect(has(kit, 'debug', 'kition-kdm', 'dddd')).toBe(false)
  })

  it('pass when there was no cache to restore', async () => {
    const kit = await temporary()
    await writeFile(join(kit, 'Cargo.lock'), lock(pin('1')))
    expect(dropOldBuilds(kit)).toBe('')
  })

  it('are cleaned in every job that saves one, right after they are restored', () => {
    for (const [name, job] of Object.entries(jobs)) {
      const steps = job.steps ?? []
      const cache = steps.findIndex((step) => step.uses?.startsWith('Swatinem/rust-cache@'))
      if (cache < 0 || String(steps[cache]!.with?.['save-if']) === 'false') continue
      expect(steps[cache + 1]!.uses, name).toBe('KitionAI/kition/.github/actions/drop-old-sdk-builds@main')
      expect(steps[cache + 1]!.if, name).toContain("steps.rust-cache.outputs.cache-hit != 'true'")
    }
  })
})

describe('the disk of the KHP check', () => {
  const steps = jobs.khp!.steps!
  const room = steps.findIndex((step) => step.name === 'Make room on the disk')

  /** Runs the step on a disk with `free` GB, where every tool holds 3 GB. */
  async function makeRoom(free: number) {
    const root = await temporary()
    await writeFile(join(root, 'free'), String(free))
    await writeFile(join(root, 'df'), `#!/bin/sh\nprintf 'Avail\\n %sG\\n' "$(cat ${root}/free)"\n`)
    await writeFile(join(root, 'sudo'), `#!/bin/sh\necho "$*" >> ${root}/removed\necho $(($(cat ${root}/free) + 3)) > ${root}/free\n`)
    await Promise.all(['df', 'sudo'].map((name) => chmod(join(root, name), 0o755)))
    const result = spawnSync('bash', ['-e', '-c', steps[room]!.run!], {
      encoding: 'utf8', env: { ...process.env, PATH: `${root}:${process.env.PATH}` },
    })
    expect(result.status).toBe(0)
    const removed = existsSync(join(root, 'removed')) ? readFileSync(join(root, 'removed'), 'utf8').trim().split('\n') : []
    return { log: result.stdout, removed }
  }

  it('is printed first, before the cache is restored', () => {
    expect(room).toBe(0)
  })

  it('is left as it is when there is enough', async () => {
    expect(await makeRoom(85)).toEqual({ log: 'free: 85 GB\n', removed: [] })
  })

  it('loses only as many of the runner\'s own tools as it takes', async () => {
    const { log, removed } = await makeRoom(12)
    expect(log).toMatch(/^free: 12 GB\nfree: 15 GB without /)
    expect(removed).toEqual(['rm -rf /opt/hostedtoolcache/CodeQL', 'rm -rf /usr/share/swift', 'rm -rf /opt/google'])
  })
})
