import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectTimeravelStrategy } from './timeravelStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes time-travel SQL only to MariaDB for every ConnType', () => {
  for (const connType of connTypes) {
    assert.equal(selectTimeravelStrategy(connType).supported, connType === 'mariadb', connType)
  }
})

test('preserves byte-exact MariaDB time-travel preview and delete SQL', () => {
  const strategy = selectTimeravelStrategy('mariadb')
  const base = {
    schema: 'app', table: 'orders', columns: '*', whereClause: 'id = 7',
    asOf: '2026-12-12 10:11:12', fromTs: '2026-12-11 10:11:12', toTs: '2026-12-12 10:11:12',
  }
  assert.equal(strategy.buildPreview({ ...base, mode: 'AS_OF' }), "SELECT *\nFROM `app`.`orders` FOR SYSTEM_TIME AS OF TIMESTAMP '2026-12-12 10:11:12' WHERE id = 7;")
  assert.equal(strategy.buildPreview({ ...base, mode: 'BETWEEN' }), "SELECT *\nFROM `app`.`orders` FOR SYSTEM_TIME BETWEEN TIMESTAMP '2026-12-11 10:11:12' AND TIMESTAMP '2026-12-12 10:11:12' WHERE id = 7;")
  assert.equal(strategy.buildPreview({ ...base, mode: 'FROM_TO' }), "SELECT *\nFROM `app`.`orders` FOR SYSTEM_TIME FROM TIMESTAMP '2026-12-11 10:11:12' TO TIMESTAMP '2026-12-12 10:11:12' WHERE id = 7;")
  assert.equal(strategy.buildPreview({ ...base, mode: 'ALL' }), 'SELECT *\nFROM `app`.`orders` FOR SYSTEM_TIME ALL WHERE id = 7;')
  assert.equal(strategy.buildPreview({ ...base, table: '  ', mode: 'ALL' }), '-- 请先填写表名')
  assert.equal(strategy.buildDeleteHistory('app', 'orders', '2026-12-11 10:11:12'), "DELETE HISTORY FROM `app`.`orders` BEFORE SYSTEM_TIME TIMESTAMP '2026-12-11 10:11:12'")
  assert.equal(strategy.buildPreview({ ...base, schema: '', table: 'odd`name', whereClause: '  x = 1  ', mode: 'ALL' }), 'SELECT *\nFROM `odd`name` FOR SYSTEM_TIME ALL WHERE x = 1;')
})

test('unsupported time-travel routes fail explicitly', () => {
  for (const connType of connTypes.filter(type => type !== 'mariadb')) {
    const strategy = selectTimeravelStrategy(connType)
    assert.throws(() => strategy.buildPreview({
      schema: 'app', table: 't', mode: 'ALL', columns: '*', whereClause: '',
      asOf: '', fromTs: '', toTs: '',
    }), /不支持连接类型/)
    assert.throws(() => strategy.buildDeleteHistory('app', 't', '2026-01-01 00:00:00'), /不支持连接类型/)
  }
})
