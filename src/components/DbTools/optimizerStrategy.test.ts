import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectOptimizerStrategy } from './optimizerStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes optimizer SQL only to MariaDB for every ConnType', () => {
  for (const connType of connTypes) {
    assert.equal(selectOptimizerStrategy(connType).supported, connType === 'mariadb', connType)
  }
})

test('preserves byte-exact MariaDB optimizer queries and mutations', () => {
  const strategy = selectOptimizerStrategy('mariadb')
  assert.equal(strategy.switchesQuery(), 'SELECT @@optimizer_switch')
  assert.equal(strategy.histogramQuery("app's"), "SELECT db_name, table_name, column_name,                      nulls_ratio, avg_length,                      avg_frequency, hist_type               FROM mysql.column_stats               WHERE db_name = 'app''s'               ORDER BY table_name, column_name               LIMIT 200")
  assert.equal(strategy.applySwitchSql('index_merge=on,mrr=off', false), "SET SESSION optimizer_switch='index_merge=on,mrr=off'")
  assert.equal(strategy.applySwitchSql('index_merge=on,mrr=off', true), "SET GLOBAL optimizer_switch='index_merge=on,mrr=off'")
  assert.equal(strategy.analyzeTarget('app`db', 'order`items'), '`app``db`.`order``items`')
  assert.equal(strategy.analyzeSql('`app`.`orders`'), 'ANALYZE TABLE `app`.`orders` PERSISTENT FOR ALL')
})

test('unsupported optimizer routes fail explicitly', () => {
  for (const connType of connTypes.filter(type => type !== 'mariadb')) {
    const strategy = selectOptimizerStrategy(connType)
    assert.throws(() => strategy.switchesQuery(), /不支持连接类型/)
  }
})
