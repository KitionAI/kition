import { describe, expect, it } from 'vitest'

import { readTerminalLines, terminalBytes } from './agentTerminal'

function body(parts: string[]) {
  const encoder = new TextEncoder()
  return new ReadableStream<Uint8Array>({
    start(controller) {
      parts.forEach((part) => controller.enqueue(encoder.encode(part)))
      controller.close()
    },
  })
}

describe('agent terminal stream', () => {
  it('reads output and exit lines split anywhere, and decodes the bytes', async () => {
    const lines: unknown[] = []
    await readTerminalLines(body(['{"seq":1,"data":"aGk=', '"}\n{"seq":2,"data":"G1sxbQ=="}\n{"exi', 'ted":0}']), (line) => lines.push(line))
    expect(lines).toEqual([{ seq: 1, data: 'aGk=' }, { seq: 2, data: 'G1sxbQ==' }, { exited: 0 }])
    expect(Array.from(terminalBytes('G1sxbQ=='))).toEqual([27, 91, 49, 109])
    expect(new TextDecoder().decode(terminalBytes('aGk='))).toBe('hi')
  })
})
