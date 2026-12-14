import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectTxMonitorStrategy } from './txMonitorStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

const MYSQL_SQL = `SELECT \
             trx_mysql_thread_id, \
             (SELECT user FROM information_schema.PROCESSLIST WHERE ID = trx_mysql_thread_id LIMIT 1) AS user, \
             (SELECT db   FROM information_schema.PROCESSLIST WHERE ID = trx_mysql_thread_id LIMIT 1) AS db, \
             DATE_FORMAT(trx_started, '%Y-%m-%d %H:%i:%s') AS trx_started, \
             TIMESTAMPDIFF(SECOND, trx_started, NOW()) AS elapsed, \
             trx_state, \
             LEFT(trx_query, 200) AS trx_query, \
             trx_wait_started IS NOT NULL AS lock_wait \
           FROM information_schema.INNODB_TRX \
           ORDER BY elapsed DESC LIMIT 50`

const POSTGRES_SQL = `SELECT \
             pid::text, usename, datname, \
             to_char(xact_start, 'YYYY-MM-DD HH24:MI:SS') AS xact_start, \
             EXTRACT(EPOCH FROM (NOW() - xact_start))::int AS elapsed, \
             state, left(query, 200) AS query, \
             wait_event IS NOT NULL AS lock_wait \
           FROM pg_stat_activity \
           WHERE xact_start IS NOT NULL AND pid <> pg_backend_pid() \
           ORDER BY elapsed DESC NULLS LAST LIMIT 50`

test('transaction monitor routes the mounted MySQL family to its existing SQL', () => {
  for (const connType of ['mysql', 'mariadb', 'tidb', 'oceanBase'] as const) {
    assert.equal(selectTxMonitorStrategy(connType).sql, MYSQL_SQL, connType)
  }
})

test('transaction monitor preserves its PostgreSQL-family SQL and legacy fallback', () => {
  for (const connType of ['postgres', 'kingBase', 'openGauss'] as const) {
    assert.equal(selectTxMonitorStrategy(connType).sql, POSTGRES_SQL, connType)
  }
  for (const connType of connTypes.filter(type => !['postgres', 'kingBase', 'openGauss'].includes(type))) {
    assert.equal(selectTxMonitorStrategy(connType).sql, MYSQL_SQL, connType)
  }
  assert.equal(selectTxMonitorStrategy('legacy-db').sql, MYSQL_SQL)
})

test('transaction monitor row mapping preserves positional fields, null defaults, and lock booleans', () => {
  const mapRows = selectTxMonitorStrategy('mysql').mapRows
  assert.deepEqual(mapRows([
    ['17', 'db_user', 'app_db', '2026-12-12 08:30:00', '61', 'LOCK WAIT', 'UPDATE t SET v=1', '1'],
    [null, null, null, null, null, null, null, 'true'],
    ['19', 'u', 'd', 'now', 'invalid', 'active', null, 'TRUE'],
  ]), [
    { pid: '17', user: 'db_user', db: 'app_db', startTime: '2026-12-12 08:30:00', elapsed: 61, state: 'LOCK WAIT', info: 'UPDATE t SET v=1', lockWait: true },
    { pid: '', user: '', db: '', startTime: '', elapsed: 0, state: '', info: '', lockWait: true },
    { pid: '19', user: 'u', db: 'd', startTime: 'now', elapsed: 0, state: 'active', info: '', lockWait: false },
  ])
})
