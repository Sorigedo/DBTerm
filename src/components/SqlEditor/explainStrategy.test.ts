import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { buildExplainSql } from './explainStrategy.ts'

const cases: readonly [ConnType, string][] = [
  ['local', 'EXPLAIN SELECT 1'],
  ['ssh', 'EXPLAIN SELECT 1'],
  ['mysql', 'EXPLAIN SELECT 1'],
  ['postgres', 'EXPLAIN (FORMAT TEXT) SELECT 1'],
  ['sqlite', 'EXPLAIN QUERY PLAN SELECT 1'],
  ['redis', 'EXPLAIN SELECT 1'],
  ['tidb', 'EXPLAIN SELECT 1'],
  ['oceanBase', 'EXPLAIN SELECT 1'],
  ['mariadb', 'EXPLAIN SELECT 1'],
  ['kingBase', 'EXPLAIN (FORMAT TEXT) SELECT 1'],
  ['openGauss', 'EXPLAIN (FORMAT TEXT) SELECT 1'],
  ['clickHouse', 'EXPLAIN PLAN SELECT 1'],
  ['mongodb', 'EXPLAIN SELECT 1'],
  ['duckdb', 'EXPLAIN SELECT 1'],
  ['sqlServer', 'SET STATISTICS PROFILE ON\nSELECT 1\nSET STATISTICS PROFILE OFF'],
  ['oracle', 'EXPLAIN PLAN FOR SELECT 1;\nSELECT * FROM TABLE(DBMS_XPLAN.DISPLAY)'],
]

test('preserves the existing EXPLAIN SQL for every ConnType', () => {
  for (const [connType, expected] of cases) {
    assert.equal(buildExplainSql(connType, 'SELECT 1'), expected, connType)
  }
})
