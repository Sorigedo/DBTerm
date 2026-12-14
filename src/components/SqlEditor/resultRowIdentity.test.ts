import test from 'node:test'
import assert from 'node:assert/strict'
import { projectResultRows, rowRangeSourceIndices, projectResultView, narrowResultCandidates, sourceIndexAt, visibleIndexOf, viewRangeSourceIndices, isResultViewSettled } from './resultRowIdentity.ts'

test('deferred result matching is blocked until filter and sort state catches up', () => {
  assert.equal(isResultViewSettled('new', 'old', 1, 0, 2, 2, false, true), false)
  assert.equal(isResultViewSettled('new', 'new', 1, 1, 2, 2, true, true), true)
})

test('unfiltered result view shares original rows without per-row identities or copied arrays', () => {
  const rows = Array.from({ length: 100000 }, (_, i) => [String(i)])
  const view = projectResultView(rows)
  assert.equal(view.rows, rows)
  assert.equal(view.sourceIndices, null)
  assert.equal(sourceIndexAt(view, 99999), 99999)
  assert.equal(sourceIndexAt(view, 100000), -1)
  assert.equal(visibleIndexOf(view, -1), -1)
  assert.deepEqual(viewRangeSourceIndices(view, 4, 1), [1, 2, 3, 4])
})
test('compact result projection preserves duplicate positions, filters, sort and source edits', () => {
  const same = ['0002', 'a']
  const rows = [['9007199254740993', 'z'], same, same, ['3', 'b']]
  const view = projectResultView(rows, row => row[1] !== 'z', (a, b) => b[1].localeCompare(a[1]))
  assert.deepEqual(view.sourceIndices, [3, 1, 2])
  assert.equal(view.rows[1], same)
  assert.equal(sourceIndexAt(view, 2), 2)
  assert.equal(visibleIndexOf(view, 1), 1)
  assert.deepEqual(viewRangeSourceIndices(view, 2, 3), [3, 1, 2])
  assert.deepEqual(viewRangeSourceIndices(view, 0, 3), [])
  assert.equal(rows[0][0], '9007199254740993')
})

test('longer case-insensitive filters can reuse prior matching source indices', () => {
  const rows = [['Alpha'], ['alphabet'], ['beta'], ['ALPINE']]
  const first = projectResultView(rows, row => row[0].toLowerCase().includes('alp'))
  const candidates = narrowResultCandidates(first.sourceIndices, ' alp ', 'ALPH', 0, 0)
  let inspected = 0
  const next = projectResultView(rows, row => {
    inspected++
    return row[0].toLowerCase().includes('alph')
  }, undefined, candidates)

  assert.deepEqual(first.sourceIndices, [0, 1, 3])
  assert.deepEqual(next.rows, [rows[0], rows[1]])
  assert.deepEqual(next.sourceIndices, [0, 1])
  assert.equal(inspected, 3)
})

test('filter narrowing falls back to a full scan when query scope changes', () => {
  const previous = projectResultView([['a'], ['b']], row => row[0].includes('a'))
  assert.equal(narrowResultCandidates(previous.sourceIndices, 'a', '', 0, 0), undefined)
  assert.equal(narrowResultCandidates(previous.sourceIndices, 'a', 'ab', 0, 1), undefined)
  assert.equal(narrowResultCandidates(previous.sourceIndices, 'a', 'ab', 0, 0, false), undefined)
})

test('compact projections match original row identities for all filter and sort combinations', () => {
  const rows = Array.from({ length: 100 }, (_, i) => [String(i % 7), String(i)])
  const filters = [undefined, (row: string[]) => Number(row[1]) % 3 === 0, () => false]
  const sorts = [undefined, (a: string[], b: string[]) => Number(a[0]) - Number(b[0]), (a: string[], b: string[]) => Number(b[0]) - Number(a[0])]
  for (const include of filters) for (const compare of sorts) {
    const previous = projectResultRows(rows, include ?? (() => true), compare)
    const current = projectResultView(rows, include, compare)
    assert.deepEqual(current.rows, previous.map(item => item.row))
    for (let i = 0; i < previous.length; i++) {
      assert.equal(sourceIndexAt(current, i), previous[i].sourceIndex)
      assert.equal(visibleIndexOf(current, previous[i].sourceIndex), i)
    }
    if (previous.length) assert.deepEqual(viewRangeSourceIndices(current, previous.at(-1)!.sourceIndex, previous[0].sourceIndex), previous.map(item => item.sourceIndex))
  }
})

test('sort filter and virtual window retain original row IDs and exact keys', () => {
  const source = [['9007199254740993', 'z'], ['0002', 'a'], ['3', 'b']]
  const visible = projectResultRows(source, row => row[1] !== 'z', (a, b) => b[1].localeCompare(a[1]))
  assert.deepEqual(visible.map(r => r.sourceIndex), [2, 1])
  const window = visible.slice(1, 2)
  assert.equal(source[window[0].sourceIndex][0], '0002')
  assert.equal(window[0].row, source[1])
  assert.deepEqual(rowRangeSourceIndices(visible, 2, 1), [2, 1])
  assert.deepEqual(source, [['9007199254740993', 'z'], ['0002', 'a'], ['3', 'b']])
})

test('identical values and reused array references still retain distinct source positions', () => {
  const same = ['1', 'a']
  const visible = projectResultRows([same, same, ['1', 'a']], () => true)
  assert.deepEqual(visible.map(r => r.sourceIndex), [0, 1, 2])
})

test('changing result creates a fresh projection without old source identities', () => {
  const old = projectResultRows([['A'], ['B']], () => true).reverse()
  const fresh = projectResultRows([['C']], () => true)
  assert.equal(old[0].sourceIndex, 1)
  assert.equal(fresh[0].sourceIndex, 0)
  assert.deepEqual(rowRangeSourceIndices(fresh, 9, 0), [])
})
