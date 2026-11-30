import assert from 'node:assert/strict'
import test from 'node:test'
import { flattenJsonRows, type JsonTreeRow, type JsonValue } from './jsonTreeRows.ts'

// Preserve the previous implementation as an independent equivalence oracle.
function previousRows(value: JsonValue, collapsed: Set<string>, path = '$', depth = 0, name?: string): JsonTreeRow[] {
  if (!value || typeof value !== 'object') return [{ kind: 'primitive', key: path, name, value, depth }]
  const children = Object.entries(value as Record<string, JsonValue>)
  const isCollapsed = collapsed.has(path)
  const rows: JsonTreeRow[] = [{ kind: 'branch', key: path, path, name, value, depth, collapsed: isCollapsed, count: children.length }]
  if (!isCollapsed) {
    for (const [key, child] of children) rows.push(...previousRows(child, collapsed, `${path}.${key}`, depth + 1, key))
    rows.push({ kind: 'close', key: `${path}.__close`, value, depth })
  }
  return rows
}

test('single-array JSON flatten preserves every row and collapsed branch', () => {
  const values: JsonValue[] = [null, true, false, 0, -4.5, '中文', [], {}, { z: [1, null, { a: 'value', empty: {} }], a: { b: false }, 'dot.key': { __close: [] } }]
  const collapsedCases = [[], ['$'], ['$.z'], ['$.z.2', '$.a'], ['$.dot.key', '$.missing']]
  for (const value of values) {
    const before = JSON.stringify(value)
    for (const paths of collapsedCases) {
      const collapsed = new Set(paths)
      const actual = flattenJsonRows(value, collapsed)
      assert.deepEqual(actual, previousRows(value, collapsed))
      assert.equal(actual[0].value, value, 'rows retain original values without cloning')
      assert.deepEqual([...collapsed], paths, 'collapse state is unchanged')
    }
    assert.equal(JSON.stringify(value), before, 'input is unchanged')
  }
})

test('JSON flatten preserves explicit prefix, depth and root name', () => {
  const value: JsonValue = { "10": 'ten', "2": 'two', first: [], next: { nested: [false] } }
  for (const collapsed of [new Set<string>(), new Set(['prefix.next']), new Set(['prefix'])]) {
    assert.deepEqual(flattenJsonRows(value, collapsed, 'prefix', 4, 'root-name'), previousRows(value, collapsed, 'prefix', 4, 'root-name'))
  }
})

test('10000-object JSON flatten matches existing order and reaches the final row', () => {
  const value: JsonValue = Array.from({ length: 10000 }, (_, id) => ({ id, label: `中文-${id}`, value: 'payload' }))
  const rows = flattenJsonRows(value, new Set())
  assert.deepEqual(rows, previousRows(value, new Set()))
  assert.equal(rows.length, 50002)
  assert.deepEqual(rows[rows.length - 2], { kind: 'close', key: '$.9999.__close', value: value[9999], depth: 1 })
  assert.equal(rows[rows.length - 1].key, '$.__close')
})
