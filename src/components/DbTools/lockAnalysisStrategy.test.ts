import test from 'node:test'
import assert from 'node:assert/strict'
import { selectLockAnalysisStrategy } from './lockAnalysisStrategy.ts'

const connTypes = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

const postgresSql = `SELECT \
             a.pid AS waiting_pid, \
             a.query AS waiting_sql, \
             COALESCE(EXTRACT(EPOCH FROM (NOW() - a.query_start))::int, 0) AS waiting_secs, \
             unnest(pg_blocking_pids(a.pid)) AS blocking_pid, \
             b.query AS blocking_sql, \
             COALESCE(EXTRACT(EPOCH FROM (NOW() - b.query_start))::int, 0) AS blocking_secs, \
             COALESCE(l.locktype, 'unknown') AS lock_type, \
             COALESCE(l.relation::regclass::text, '—') AS lock_table \
           FROM pg_stat_activity a \
           LEFT JOIN pg_stat_activity b ON b.pid = ANY(pg_blocking_pids(a.pid)) \
           LEFT JOIN pg_locks l ON l.pid = a.pid AND NOT l.granted \
           WHERE cardinality(pg_blocking_pids(a.pid)) > 0 \
             AND a.pid <> pg_backend_pid() \
           LIMIT 50`

const innodbSql = `SELECT \
             r.trx_mysql_thread_id AS waiting_pid, \
             r.trx_query AS waiting_sql, \
             TIMESTAMPDIFF(SECOND, r.trx_wait_started, NOW()) AS waiting_secs, \
             b.trx_mysql_thread_id AS blocking_pid, \
             b.trx_query AS blocking_sql, \
             TIMESTAMPDIFF(SECOND, b.trx_started, NOW()) AS blocking_secs, \
             lw.lock_type AS lock_type, \
             lw.lock_table AS lock_table \
           FROM information_schema.INNODB_TRX r \
           JOIN information_schema.INNODB_LOCK_WAITS lw ON lw.requesting_trx_id = r.trx_id \
           JOIN information_schema.INNODB_LOCKS lw2 ON lw2.lock_id = lw.blocking_lock_id \
           JOIN information_schema.INNODB_TRX b ON b.trx_id = lw.blocking_trx_id \
           LIMIT 50`

test('lock analysis keeps each ConnType on its existing primary SQL and source label', () => {
  for (const connType of connTypes) {
    const strategy = selectLockAnalysisStrategy(connType)
    const postgres = ['postgres', 'kingBase', 'openGauss'].includes(connType)
    const maria = connType === 'mariadb'

    assert.equal(strategy.primarySql, postgres ? postgresSql : innodbSql, connType)
    assert.equal(
      strategy.sourceLabel,
      postgres
        ? '来源: pg_locks + pg_stat_activity'
        : maria
          ? '来源: INNODB_TRX + METADATA_LOCK_INFO'
          : '来源: INNODB_TRX / INNODB_LOCK_WAITS',
      connType,
    )
    assert.deepEqual(
      strategy.metadataLock,
      maria
        ? {
            sql: 'SELECT THREAD_ID, OBJECT_TYPE, OBJECT_SCHEMA, OBJECT_NAME, LOCK_TYPE, LOCK_DURATION FROM information_schema.METADATA_LOCK_INFO LIMIT 50',
            title: '元数据锁（MDL）',
            pluginMissing: '插件未启用 — 执行 INSTALL SONAME \'metadata_lock_info\' 后刷新',
          }
        : null,
      connType,
    )
  }
})

test('unknown lock analysis types retain the existing InnoDB fallback', () => {
  assert.deepEqual(selectLockAnalysisStrategy('legacy-db'), {
    primarySql: innodbSql,
    sourceLabel: '来源: INNODB_TRX / INNODB_LOCK_WAITS',
    metadataLock: null,
  })
})
