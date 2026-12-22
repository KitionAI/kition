import { describe, expect, it } from 'vitest'
// @ts-expect-error: a plain Node script without type declarations.
import { integrationTests, madeByAnotherJob, shardCommands, shardTests } from './kit-ci-rust.mjs'

const target = (kind: string, name: string, more = {}) => ({ kind: [kind], name, test: kind !== 'example' && kind !== 'bench', ...more })
const metadata = (...crates: ReturnType<typeof target>[][]) => ({ packages: crates.map((targets, index) => ({ name: `crate-${index}`, targets })) })

describe('kit-ci-rust', () => {
  it('puts every integration test in exactly one shard, the same way each time', () => {
    const names = Array.from({ length: 157 }, (_, index) => `test_${index}`)
    const tests = integrationTests(metadata([target('lib', 'engine'), ...names.map((name) => target('test', name))], [target('test', 'test_3'), target('example', 'demo')]))
    expect(tests.get('test_3')).toBe(2)
    for (const count of [1, 2, 3, 4]) {
      const shards = shardTests(tests, count)
      expect(shards).toHaveLength(count)
      expect(shards.flat().sort()).toEqual([...names].sort())
      expect(shardTests(new Map([...tests].reverse()), count)).toEqual(shards)
    }
    const sizes = shardTests(tests, 4).map((shard: string[]) => shard.length)
    expect(Math.max(...sizes.slice(1)) - Math.min(...sizes.slice(1))).toBeLessThanOrEqual(1)
    expect(sizes[0]).toBeLessThan(sizes[1])
  })

  it('runs the unit and documentation tests and builds the examples once', () => {
    const tests = integrationTests(metadata([target('test', 'a'), target('test', 'b')]))
    const commands = [1, 2].map((index) => shardCommands(tests, index, 2).map((command: string[]) => command.join(' ')))
    expect(commands[0]).toContain('test --workspace --no-fail-fast --lib --bins')
    expect(commands[0]).toContain('test --workspace --no-fail-fast --doc')
    expect(commands[0]).toContain('build --workspace --examples')
    expect(commands[1]).toEqual(['build --workspace --bins', expect.stringMatching(/^test --workspace --no-fail-fast --test [ab]$/)])
  })

  it('names no empty test list, which cargo would read as every test', () => {
    const commands = shardCommands(integrationTests(metadata([target('lib', 'engine')])), 2, 2)
    expect(commands).toEqual([['build', '--workspace', '--bins']])
  })

  it('refuses a target whose tests a shard would lose or add', () => {
    expect(() => integrationTests(metadata([target('example', 'demo', { test: true })]))).toThrow('demo')
    expect(() => integrationTests(metadata([target('test', 'slow', { test: false })]))).toThrow('slow')
    expect(() => integrationTests(metadata([target('test', 'gpu', { 'required-features': ['gpu'] })]))).toThrow('gpu')
  })

  it('leaves out of xtask only what other jobs of the run check', () => {
    const made = (command: string) => madeByAnotherJob(command.split(' '))
    for (const command of [
      'fmt --all -- --check',
      'fmt --all --check',
      'clippy --workspace --all-targets -- -D warnings',
      'clippy --workspace --all-targets --keep-going -- -D warnings',
      'test --workspace',
      'test --workspace --lib --bins --tests',
      'test --workspace --doc',
    ]) {
      expect(made(command), command).toBe(true)
    }
    for (const command of [
      'fmt --all',
      'clippy --target wasm32-unknown-unknown -p kit -- -D warnings',
      'clippy --workspace --all-targets',
      'clippy --workspace --all-targets --release -- -D warnings',
      'test -q -p kit -- --list',
      'test --workspace --release',
      'test --workspace -- --ignored',
      'build --workspace',
      'metadata --no-deps',
    ]) {
      expect(made(command), command).toBe(false)
    }
  })
})
