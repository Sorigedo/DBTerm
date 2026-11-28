import assert from 'node:assert/strict'
import { test } from 'node:test'
import { getVirtualRowRange } from './virtualRows.ts'

test('virtual row range bounds a large list and accounts for skipped rows', () => {
  assert.deepEqual(getVirtualRowRange(10_000, 32_000, 320, 32, 4), {
    start: 996,
    end: 1_014,
    top: 31_872,
    bottom: 287_552,
  })
})

test('virtual row range clamps at list boundaries', () => {
  assert.deepEqual(getVirtualRowRange(20, 0, 64, 32, 3), {
    start: 0,
    end: 8,
    top: 0,
    bottom: 384,
  })
  assert.deepEqual(getVirtualRowRange(20, 10_000, 64, 32, 3), {
    start: 20,
    end: 20,
    top: 640,
    bottom: 0,
  })
})

test('virtual row range handles empty and invalid dimensions', () => {
  assert.deepEqual(getVirtualRowRange(0, 0, 100, 32), { start: 0, end: 0, top: 0, bottom: 0 })
  assert.deepEqual(getVirtualRowRange(10, 0, 100, 0), { start: 0, end: 0, top: 0, bottom: 0 })
})
