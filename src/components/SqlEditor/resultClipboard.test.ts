import assert from 'node:assert/strict'
import test from 'node:test'
import { formatSelectedRowsTsv } from './resultClipboard.ts'

test('formats selected clipboard rows above 32 MiB without truncating data', () => {
  const payload = 'x'.repeat(16 * 1024 * 1024 + 1)
  const text = formatSelectedRowsTsv([[payload]])

  assert.equal(text.length, payload.length)
  assert.equal(text, payload)
})
