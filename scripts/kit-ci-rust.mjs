#!/usr/bin/env node
// One shard of a kit's Rust tests for .github/workflows/kit-ci.yml, and the cargo its `cargo xtask
// ci` runs with there. The shards of one commit together run what `cargo test --workspace` runs.
//
//   node scripts/kit-ci-rust.mjs test <kit checkout> --shard <i>/<n> [--list]
//   node scripts/kit-ci-rust.mjs cargo <cargo arguments>
//
// test    Every integration test (a `tests/` target) is in exactly one shard, chosen by its name
//         from `cargo metadata`, so the shards agree without talking to each other; tests of the same
//         name in several crates go together, since `--test <name>` picks them all. Shard 1 also runs
//         the unit tests and the documentation tests and builds the examples. Each shard compiles
//         only its own tests. --list prints the shard and runs nothing.
// cargo   Runs cargo with these arguments, except for the three checks that other jobs of the same
//         run make on the same commit: the formatting check, clippy of the whole workspace, and
//         the workspace's tests. Anything else, also a narrower test or clippy, goes to cargo.
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

/** Shard 1's unit and documentation tests, as a part of one shard's share of integration tests. */
const UNITS_SHARE = 0.4

/** The integration tests `cargo test --workspace` runs: name to how many crates have one so named. */
export function integrationTests(metadata) {
  const tests = new Map()
  for (const { name: crate, targets } of metadata.packages) {
    for (const target of targets) {
      if (!target.kind.includes('test')) {
        if (target.test && target.kind.some((kind) => kind === 'example' || kind === 'bench')) {
          throw new Error(`${crate}: the ${target.kind[0]} ${target.name} has tests (test = true), which no shard runs`)
        }
        continue
      }
      // `--test <name>` runs a target that `cargo test` skips, and fails for a missing feature.
      if (!target.test || target['required-features']?.length) {
        throw new Error(`${crate}: the test ${target.name} is off by default (test = false or required-features), which a shard cannot say`)
      }
      tests.set(target.name, (tests.get(target.name) ?? 0) + 1)
    }
  }
  return tests
}

/** Which tests each of `count` shards runs: every test once, about as many crates' tests each. */
export function shardTests(tests, count) {
  const total = [...tests.values()].reduce((sum, size) => sum + size, 0)
  const shards = Array.from({ length: count }, (_, index) => ({ size: index === 0 ? (total / count) * UNITS_SHARE : 0, names: [] }))
  const order = [...tests].sort(([a, sizeA], [b, sizeB]) => sizeB - sizeA || (a < b ? -1 : 1))
  for (const [name, size] of order) {
    const least = shards.reduce((best, shard) => (shard.size < best.size ? shard : best))
    least.size += size
    least.names.push(name)
  }
  return shards.map((shard) => shard.names.sort())
}

/** The cargo commands of shard `index` (from 1). */
export function shardCommands(tests, index, count) {
  const shards = shardTests(tests, count)
  const run = shards.flat()
  if (run.length !== tests.size || run.some((name) => !tests.has(name))) throw new Error('the shards do not hold every test once')
  // Every program of the workspace first: a test may start one of another crate.
  const commands = [['build', '--workspace', '--bins']]
  if (index === 1) {
    commands.push(['test', '--workspace', '--no-fail-fast', '--lib', '--bins'], ['test', '--workspace', '--no-fail-fast', '--doc'], ['build', '--workspace', '--examples'])
  }
  const names = shards[index - 1]
  if (names.length) commands.push(['test', '--workspace', '--no-fail-fast', ...names.flatMap((name) => ['--test', name])])
  return commands
}

/** Whether another job of the run makes this check: `Rust` the first two, `Rust tests` the third. */
export function madeByAnotherJob(args) {
  const [command, ...rest] = args
  const only = (allowed) => rest.every((arg) => allowed.includes(arg))
  if (command === 'fmt') return rest.includes('--check') && only(['--all', '--', '--check'])
  if (command === 'clippy') {
    return ['--workspace', '--all-targets', '-D', 'warnings'].every((arg) => rest.includes(arg)) && only(['--workspace', '--all-targets', '--keep-going', '--', '-D', 'warnings'])
  }
  if (command === 'test') return rest.includes('--workspace') && only(['--workspace', '--no-fail-fast', '--lib', '--bins', '--tests', '--doc'])
  return false
}

const cargo = (args, options = {}) => spawnSync('cargo', args, { stdio: 'inherit', ...options })

function main([mode, ...args]) {
  if (mode === 'cargo') {
    if (madeByAnotherJob(args)) {
      console.log(`kit-ci: \`cargo ${args.join(' ')}\` is another job of this run`)
      return 0
    }
    return cargo(args).status ?? 1
  }
  const [repo, flag, shard, list] = args
  const [, index, count] = /^([1-9]\d*)\/([1-9]\d*)$/.exec(shard ?? '')?.map(Number) ?? []
  if (mode !== 'test' || !repo || flag !== '--shard' || !index || index > count || (list && list !== '--list')) {
    console.error('usage: node scripts/kit-ci-rust.mjs test <kit checkout> --shard <i>/<n> [--list]\n       node scripts/kit-ci-rust.mjs cargo <cargo arguments>')
    return 2
  }
  const cwd = path.resolve(repo)
  const metadata = cargo(['metadata', '--no-deps', '--format-version', '1'], { cwd, stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 256 << 20 })
  if (metadata.status !== 0) return metadata.status ?? 1
  const tests = integrationTests(JSON.parse(metadata.stdout))
  const commands = shardCommands(tests, index, count)
  console.log(`shard ${index} of ${count}: ${shardTests(tests, count)[index - 1].length} of ${tests.size} integration tests${index === 1 ? ', the unit and documentation tests' : ''}`)
  // Each command runs to its end, so one run reports every failure.
  let status = 0
  for (const command of commands) {
    console.log(`cargo ${command.join(' ')}`)
    if (!list) status = cargo(command, { cwd }).status === 0 ? status : 1
  }
  return status
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv.slice(2))
  } catch (error) {
    console.error(error.message)
    process.exitCode = 1
  }
}
