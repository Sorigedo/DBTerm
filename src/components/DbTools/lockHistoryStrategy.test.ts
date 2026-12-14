import test from 'node:test'
import assert from 'node:assert/strict'
import { selectLockHistoryStrategy } from './lockHistoryStrategy.ts'

const connTypes = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

const lockWaitSql = `SELECT
          r.THREAD_ID  AS waiting_thread,
          r.SQL_TEXT   AS waiting_query,
          COALESCE(TIMESTAMPDIFF(SECOND, r.TIMER_START / 1000000000000, SYSDATE(6)), 0) AS waiting_secs,
          b.THREAD_ID  AS blocking_thread,
          b.SQL_TEXT   AS blocking_query,
          w.OBJECT_SCHEMA,
          w.OBJECT_NAME,
          w.LOCK_TYPE
        FROM performance_schema.data_lock_waits w
        JOIN performance_schema.events_statements_current r
          ON r.THREAD_ID = w.REQUESTING_ENGINE_LOCK_ID
        JOIN performance_schema.events_statements_current b
          ON b.THREAD_ID = w.BLOCKING_ENGINE_LOCK_ID
        LIMIT 50`

test('lock history preserves per-ConnType wait support, reason text, and exact SQL', () => {
  for (const connType of connTypes) {
    const strategy = selectLockHistoryStrategy(connType)
    const unsupported = ['mariadb', 'tidb', 'oceanBase'].includes(connType)
    const reason = connType === 'mariadb'
      ? 'MariaDB 没有 performance_schema.data_lock_waits 表（该表为 MySQL 8.0 引入）。可改用 information_schema.INNODB_LOCK_WAITS 查看锁等待。'
      : connType === 'tidb'
        ? 'TiDB 无 performance_schema，请改用 information_schema.DATA_LOCK_WAITS / CLUSTER_TIDB_TRX 查看锁等待与事务。'
        : 'OceanBase（MySQL 模式）无 performance_schema.data_lock_waits 表。可改用 gv$ 系列视图查看锁等待。'

    assert.deepEqual(
      strategy.lockWaits,
      { sql: lockWaitSql, supported: !unsupported, reason: unsupported ? reason : null },
      connType,
    )

    const deadlockUnsupported = connType === 'tidb' || connType === 'oceanBase'
    const deadlockReason = connType === 'tidb'
      ? 'TiDB 不支持 SHOW ENGINE INNODB STATUS。可查询 information_schema.DEADLOCKS / CLUSTER_DEADLOCKS 获取死锁信息。'
      : 'OceanBase 不支持 SHOW ENGINE INNODB STATUS（无 InnoDB 引擎）。'
    assert.deepEqual(
      strategy.deadlocks,
      {
        sql: 'SHOW ENGINE INNODB STATUS',
        supported: !deadlockUnsupported,
        reason: deadlockUnsupported ? deadlockReason : null,
      },
      connType,
    )
  }
})

test('missing and unknown lock history types retain the existing MySQL SQL fallback', () => {
  const expected = {
    lockWaits: { sql: lockWaitSql, supported: true, reason: null },
    deadlocks: { sql: 'SHOW ENGINE INNODB STATUS', supported: true, reason: null },
  }
  assert.deepEqual(selectLockHistoryStrategy(undefined), expected)
  assert.deepEqual(selectLockHistoryStrategy('legacy-db'), expected)
})
