import assert from 'node:assert/strict'
import test from 'node:test'
import { decodeSshOutput, createTransferMarkerDetector } from './sshOutput.ts'

test('SSH output preserves every byte including binary transfer data', () => {
  const bytes = Uint8Array.from({ length: 65536 }, (_, i) => i % 256)
  assert.deepEqual(decodeSshOutput(Buffer.from(bytes).toString('base64')), bytes)
})
test('transfer marker detection handles every split, repeated prefixes and arbitrary bytes', () => {
  const marker = new TextEncoder().encode('TRZSZ:TRANSFER:')
  for (let i = 0; i < marker.length; i++) {
    const detect = createTransferMarkerDetector()
    assert.equal(detect(marker.subarray(0, i)), false)
    assert.equal(detect(marker.subarray(i)), true)
    assert.equal(detect(new Uint8Array([255, 0, 27])), false)
  }
  const detect = createTransferMarkerDetector()
  assert.equal(detect(new TextEncoder().encode('TTRZSZ:TRANSFER:')), true)
  assert.equal(detect(new TextEncoder().encode('plain output')), false)
  assert.equal(detect(new TextEncoder().encode('TRZSZ:TRZSZ:TRANSFER:')), true)
})
test('SSH output preserves split UTF-8, ANSI sequences and empty packets', () => {
  const bytes = new TextEncoder().encode('中文😀\x1b[31mred\x1b[0m')
  const decoder = new TextDecoder()
  let result = ''
  for (const byte of bytes) result += decoder.decode(decodeSshOutput(Buffer.from([byte]).toString('base64')), { stream: true })
  result += decoder.decode()
  assert.equal(result, '中文😀\x1b[31mred\x1b[0m')
  assert.equal(decodeSshOutput('').length, 0)
  assert.deepEqual(decodeSshOutput([0, 255, 27]), new Uint8Array([0, 255, 27]))
})

test('byte marker scanner agrees with string detection across overlapping randomized chunks', () => {
  const marker = 'TRZSZ:TRANSFER:'
  const text = ('noise TRZSZ:TRZSZ:TRANSFER: end TTRZSZ:TRANSFER: ').repeat(100)
  let seed = 17
  for (let round = 0; round < 20; round++) {
    const detect = createTransferMarkerDetector()
    let tail = ''
    for (let offset = 0; offset < text.length;) {
      seed = (seed * 1664525 + 1013904223) >>> 0
      const chunk = text.slice(offset, offset + 1 + seed % 80)
      offset += chunk.length
      const expected = (tail + chunk).includes(marker)
      assert.equal(detect(new TextEncoder().encode(chunk)), expected)
      tail = expected ? '' : (tail + chunk).slice(-(marker.length - 1))
    }
  }
})
