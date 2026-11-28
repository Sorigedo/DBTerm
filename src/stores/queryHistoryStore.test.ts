import assert from 'node:assert/strict'
import { test } from 'node:test'
const persisted = new Map<string, string>()
let writes = 0
Object.defineProperty(globalThis, 'localStorage', { value: {
  getItem: (key: string) => persisted.get(key) ?? null,
  setItem: (key: string, value: string) => { writes++; persisted.set(key, value) },
  removeItem: (key: string) => { persisted.delete(key) },
}, configurable: true })
Object.defineProperty(globalThis, 'window', { value: { localStorage: globalThis.localStorage }, configurable: true })
const { useQueryHistoryStore, QUERY_HISTORY_LIMITS, flushQueryHistoryPersistence } = await import('./queryHistoryStore.ts')

function reset() {
  useQueryHistoryStore.setState({ entries: [] })
}

test('caps pinned entries and retains existing favorites when new entries arrive', () => {
  reset()
  for (let i = 0; i < QUERY_HISTORY_LIMITS.maxPinnedEntries + 1; i++) {
    useQueryHistoryStore.getState().addQuery('conn', `select ${i}`, true)
  }
  const ids = useQueryHistoryStore.getState().entries.map(e => e.id)
  for (const id of ids.slice(0, QUERY_HISTORY_LIMITS.maxPinnedEntries)) {
    assert.equal(useQueryHistoryStore.getState().togglePin(id), true)
  }
  const rejectedId = ids[QUERY_HISTORY_LIMITS.maxPinnedEntries]
  assert.equal(useQueryHistoryStore.getState().togglePin(rejectedId), false)
  useQueryHistoryStore.getState().addQuery('conn', 'select newest', true)
  const entries = useQueryHistoryStore.getState().entries
  assert.equal(entries.filter(e => e.pinned).length, QUERY_HISTORY_LIMITS.maxPinnedEntries)
  assert.ok(ids.slice(0, QUERY_HISTORY_LIMITS.maxPinnedEntries).every(id => entries.some(e => e.id === id && e.pinned)))
})

test('rejects pinning when the total pinned SQL character budget would be exceeded', () => {
  reset()
  const store = useQueryHistoryStore.getState()
  const sql = 'x'.repeat(60_000)
  const ids: string[] = []
  for (let i = 0; i < 3; i++) {
    store.addQuery('conn', `${sql}${i}`, true)
    const entry = useQueryHistoryStore.getState().entries[0]
    ids.push(entry.id)
    assert.equal(useQueryHistoryStore.getState().togglePin(entry.id), true)
  }
  store.addQuery('conn', 'y'.repeat(80_000), true)
  const rejected = useQueryHistoryStore.getState().entries.find(e => e.sql.startsWith('y'))!
  assert.equal(useQueryHistoryStore.getState().togglePin(rejected.id), false)
  const entries = useQueryHistoryStore.getState().entries
  assert.equal(entries.filter(e => e.pinned).length, 3)
  assert.ok(ids.every(id => entries.some(e => e.id === id && e.pinned)))
})

test('unpinning always remains available when at the favorite budget', () => {
  reset()
  const store = useQueryHistoryStore.getState()
  store.addQuery('conn', 'select 1', true)
  const entry = useQueryHistoryStore.getState().entries[0]
  assert.equal(useQueryHistoryStore.getState().togglePin(entry.id), true)
  assert.equal(useQueryHistoryStore.getState().togglePin(entry.id), true)
  assert.equal(useQueryHistoryStore.getState().entries[0].pinned, false)
})

test('coalesces history persistence for rapid batch statements and can flush it', () => {
  reset()
  flushQueryHistoryPersistence()
  writes = 0
  const store = useQueryHistoryStore.getState()
  store.addQuery('conn', 'select 1', true)
  store.addQuery('conn', 'select 2', true)
  store.addQuery('conn', 'select 3', true)
  assert.equal(writes, 0)

  flushQueryHistoryPersistence()
  assert.equal(writes, 1)
  const stored = JSON.parse(persisted.get('dbterm-query-history')!)
  assert.deepEqual(stored.state.entries.map((entry: { sql: string }) => entry.sql), ['select 3', 'select 2', 'select 1'])
})

test('history pruning preserves legacy favorites, stable ordering, deduplication and exact budgets', () => {
  const now = Date.now()
  const item = (id: string, sql: string, at: number, pinned = false) => ({ id, connId: 'conn', sql, at, pinned, success: true })
  const fixtures = [
    Array.from({ length: 505 }, (_, i) => item(String(i), `select ${i}`, now - i, i % 80 === 0)),
    Array.from({ length: 505 }, (_, i) => item(String(i), `select ${i}`, now, true)),
    [item('expired', 'select expired', now - 31 * 86400_000), item('old-pin', 'select old', 0, true), item('oversize-pin', 'x'.repeat(100001), now, true)],
    Array.from({ length: 20 }, (_, i) => item(String(i), String(i).padEnd(100000, 'x'), now - i, i === 14)),
    [item('duplicate', 'select newest', now - 1, true), item('other', 'select other', now)],
  ]
  for (const initial of fixtures) {
    useQueryHistoryStore.setState({ entries: initial })
    useQueryHistoryStore.getState().addQuery('conn', 'select newest', false, { executionTimeMs: 3, error: 'test' })
    const actual = useQueryHistoryStore.getState().entries
    const newest = actual.find(e => e.sql === 'select newest')
    const candidate = newest ?? { id: 'unused', connId: 'conn', sql: 'select newest', success: false, at: now, pinned: false }
    let expected = [candidate, ...initial.filter(e => e !== initial.find(e => e.connId === 'conn' && e.sql === 'select newest'))]
      .filter(e => (e.pinned || now - e.at < 30 * 86400_000) && e.sql.length <= 100000)
    if (expected.length > 500) {
      const pinned = expected.filter(e => e.pinned)
      expected = [...pinned, ...expected.filter(e => !e.pinned).sort((a, b) => b.at - a.at).slice(0, Math.max(0, 500 - pinned.length))]
    }
    let chars = 0
    expected = expected.filter(e => { chars += e.sql.length; return e.pinned || chars <= 1000000 })
    assert.deepEqual(actual, expected)
    if (initial.some(e => e.id === 'duplicate')) assert.equal(newest?.id, 'duplicate')
  }
})
