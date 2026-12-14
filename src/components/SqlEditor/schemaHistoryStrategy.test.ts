import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types'
import { schemaHistorySnapshotQuery, schemaHistoryVersions } from './schemaHistoryStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes schema history version lookup for every ConnType', () => {
  for (const connType of connTypes) {
    assert.equal(
      schemaHistorySnapshotQuery(connType),
      connType === 'sqlite' ? 'PRAGMA user_version' : null,
      `version query for ${connType}`,
    )
  }
})

test('maps SQLite and DuckDB schema history versions without adding other engines', () => {
  for (const connType of connTypes) {
    const expected = connType === 'sqlite'
      ? { userVersionBefore: 0, userVersionAfter: 7 }
      : connType === 'duckdb'
        ? { userVersionBefore: 0, userVersionAfter: 0 }
        : null
    assert.deepEqual(
      schemaHistoryVersions(connType, [["7"]]),
      expected,
      `version mapping for ${connType}`,
    )
  }
})

test('preserves SQLite empty version result fallback and DuckDB zero snapshot', () => {
  assert.deepEqual(schemaHistoryVersions('sqlite', []), {
    userVersionBefore: 0,
    userVersionAfter: 0,
  })
  assert.deepEqual(schemaHistoryVersions('sqlite', [[null]]), {
    userVersionBefore: 0,
    userVersionAfter: 0,
  })
  assert.deepEqual(schemaHistoryVersions('duckdb'), {
    userVersionBefore: 0,
    userVersionAfter: 0,
  })
})
