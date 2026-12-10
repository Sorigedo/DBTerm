import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'

const source = readFileSync(new URL('./index.tsx', import.meta.url), 'utf8')

test('SSH selection copy is debounced instead of writing to the clipboard per selection event', () => {
  assert.match(source, /copyTimer\s*=\s*window\.setTimeout/)
  assert.match(source, /clearTimeout\(copyTimer\)/)
  assert.match(source, /current\s*!==\s*copySelection/)
  assert.doesNotMatch(source, /if \(useSettingsStore\.getState\(\)\.copyOnSelect\) \{\s*const s = xterm\.getSelection\(\)\s*if \(s\) navigator\.clipboard\.writeText\(s\)/s)
})

test('SSH word highlight scan yields between scrollback batches', () => {
  assert.match(source, /requestAnimationFrame\(scanBatch\)/)
  assert.match(source, /const SCAN_BATCH_SIZE\s*=\s*\d+/)
})

test('a new SSH selection cancels an in-flight highlight scan and queues the new one', () => {
  assert.doesNotMatch(source, /if \(searchOpenRef\.current \|\| hlBusy\) return/)
  assert.match(source, /cancelAnimationFrame\(scanRaf\)[\s\S]*scanToken\+\+/)
})

test('SSH search highlights repaint when xterm viewport changes', () => {
  assert.match(source, /xterm\.onScroll\(renderOverlay\)/)
  assert.match(source, /xterm\.onResize\(renderOverlay\)/)
})
