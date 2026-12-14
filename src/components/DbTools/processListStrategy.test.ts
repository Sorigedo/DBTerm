import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectProcessListStrategy } from './processListStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes SHOW EXPLAIN only for MariaDB across every ConnType', () => {
  for (const connType of connTypes) {
    assert.equal(selectProcessListStrategy(connType)?.supportsShowExplain, connType === 'mariadb', connType)
  }
  assert.equal(selectProcessListStrategy().supportsShowExplain, false)
})

test('preserves byte-exact MariaDB SHOW EXPLAIN SQL', () => {
  assert.equal(selectProcessListStrategy('mariadb')?.showExplainSql(31415), 'SHOW EXPLAIN FOR 31415')
})

test('unsupported SHOW EXPLAIN routes fail explicitly', () => {
  for (const connType of [...connTypes.filter(type => type !== 'mariadb'), undefined]) {
    const strategy = selectProcessListStrategy(connType)
    assert.throws(() => strategy.showExplainSql(1), /不支持连接类型/)
  }
})
