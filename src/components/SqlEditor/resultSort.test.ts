import assert from 'node:assert/strict'
import test from 'node:test'
import { compareResultCellValues } from './resultSort.ts'

test('sort comparator preserves numeric, timestamp and locale text ordering', () => {
  assert.ok(compareResultCellValues('2', '10') < 0)
  assert.ok(compareResultCellValues('2024-01-01', '2024-02-01') < 0)
  assert.ok(compareResultCellValues('item 2', 'item 10') < 0)
  assert.equal(compareResultCellValues('Alpha', 'alpha'), 0)
})
