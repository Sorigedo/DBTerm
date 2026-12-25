import assert from 'node:assert/strict'
import test from 'node:test'
import { calculateTableVirtualRange } from './tableVirtualization.ts'

test('virtual table range covers the viewport and keeps spacer height exact', () => {
  const first = calculateTableVirtualRange(500, 0, 260, 26, 2)
  assert.deepEqual(first, { start: 0, end: 14, topPad: 0, bottomPad: 12636 })

  const scrolled = calculateTableVirtualRange(500, 500, 260, 26, 2, 58)
  assert.deepEqual(scrolled, { start: 15, end: 29, topPad: 390, bottomPad: 12246 })

  const pastEnd = calculateTableVirtualRange(500, 1_000_000, 260, 26, 2)
  assert.deepEqual(pastEnd, { start: 500, end: 500, topPad: 13000, bottomPad: 0 })
})
