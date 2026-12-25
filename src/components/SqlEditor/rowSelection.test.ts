import assert from 'node:assert/strict'
import test from 'node:test'
import {
  emptyResultRowSelection,
  isResultRowSelected,
  iterateResultRowSelection,
  rangeResultRowSelection,
  resultRowSelectionSize,
  singleResultRowSelection,
  toggleResultRowSelection,
} from './rowSelection.ts'

test('represents a visible row range without expanding it into per-row keys', () => {
  const selection = rangeResultRowSelection(1, 3, [8, 2, 5, 1, 9])

  assert.equal(resultRowSelectionSize(selection), 3)
  assert.deepEqual([...iterateResultRowSelection(selection)], ['1', '2', '5'])
  assert.equal(isResultRowSelected(selection, '5', 2), true)
  assert.equal(isResultRowSelected(selection, '9', 4), false)
})

test('a million-row drag selection stores only one interval', () => {
  const selection = rangeResultRowSelection(0, 999_999, null)

  assert.equal(resultRowSelectionSize(selection), 1_000_000)
  assert.equal(selection.included.size, 0)
  assert.equal(selection.excluded.size, 0)
  assert.equal(isResultRowSelected(selection, '999999', 999_999), true)
})

test('projected row selections keep their source rows after the visible view changes', () => {
  const sortedView = rangeResultRowSelection(1, 3, [8, 2, 5, 1, 9])

  assert.equal(isResultRowSelected(sortedView, '2'), true)
  assert.equal(isResultRowSelected(sortedView, '5'), true)
  assert.equal(isResultRowSelected(sortedView, '1'), true)
  assert.equal(isResultRowSelected(sortedView, '8'), false)
  assert.deepEqual([...iterateResultRowSelection(sortedView)], ['1', '2', '5'])
})

test('Ctrl toggles rows inside and outside a range without expanding the range', () => {
  const range = rangeResultRowSelection(1, 3, [8, 2, 5, 1, 9])
  const excluded = toggleResultRowSelection(range, '5', 2)
  const included = toggleResultRowSelection(excluded, '9', 4)

  assert.equal(resultRowSelectionSize(included), 3)
  assert.deepEqual([...iterateResultRowSelection(included)], ['1', '2', '9'])
  assert.equal(isResultRowSelected(included, '5', 2), false)
  assert.equal(isResultRowSelected(included, '9', 4), true)
  assert.deepEqual([...iterateResultRowSelection(toggleResultRowSelection(included, '5', 2))], ['1', '2', '5', '9'])
})

test('single and empty selections retain the existing sparse selection behavior', () => {
  const one = singleResultRowSelection('4')
  assert.equal(resultRowSelectionSize(one), 1)
  assert.deepEqual([...iterateResultRowSelection(one)], ['4'])
  assert.equal(resultRowSelectionSize(emptyResultRowSelection()), 0)
})
