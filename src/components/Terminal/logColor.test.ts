import assert from 'node:assert/strict'
import test from 'node:test'
import { colorizeLog } from './logColor.ts'
const encode = (value: string) => new TextEncoder().encode(value)
test('ordinary output stays bytes; existing ANSI and arbitrary binary are untouched', () => {
  for (const value of ['plain output 中文😀', 'x'.repeat(16382), '\x1b[31mERROR: original']) assert.equal(colorizeLog(encode(value)), null)
  assert.equal(colorizeLog(new Uint8Array([0, 255, 128])), null)
})
test('every existing log pattern retains coloring', () => {
  for (const value of ['2026-11-28 12:34:56.123','pkg.sub.mod:func:12','[key=value]', '→ [请求]', '← [响应]', 'method=GET', 'method=POST', 'method=PATCH', 'method=DELETE', 'status=200', 'status=302', 'status=404', 'status=500', 'path=/api/test', '| CRITICAL |', '| ERROR |', '| WARNING |', '| SUCCESS |', '| INFO |', '| DEBUG |', '| TRACE |', 'CRITICAL: ', 'ERROR: ', 'WARNING: ', 'INFO: ', 'DEBUG: ']) {
    const colored = colorizeLog(encode(value))
    assert.ok(colored?.includes('\x1b['), value)
    assert.equal(colored.replace(/\x1b\[[0-9;]*m/g, ''), value)
  }
})
