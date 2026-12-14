export interface LockHistoryCapability {
  sql: string
  supported: boolean
  reason: string | null
}

export interface LockHistoryStrategy {
  lockWaits: LockHistoryCapability
  deadlocks: LockHistoryCapability
}

const LOCK_WAIT_SQL = `SELECT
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

const DEADLOCK_SQL = 'SHOW ENGINE INNODB STATUS'

const LOCK_WAITS_SUPPORTED: LockHistoryCapability = {
  sql: LOCK_WAIT_SQL,
  supported: true,
  reason: null,
}

const MARIADB_LOCK_WAITS: LockHistoryCapability = {
  sql: LOCK_WAIT_SQL,
  supported: false,
  reason: 'MariaDB 没有 performance_schema.data_lock_waits 表（该表为 MySQL 8.0 引入）。可改用 information_schema.INNODB_LOCK_WAITS 查看锁等待。',
}

const TIDB_LOCK_WAITS: LockHistoryCapability = {
  sql: LOCK_WAIT_SQL,
  supported: false,
  reason: 'TiDB 无 performance_schema，请改用 information_schema.DATA_LOCK_WAITS / CLUSTER_TIDB_TRX 查看锁等待与事务。',
}

const OCEANBASE_LOCK_WAITS: LockHistoryCapability = {
  sql: LOCK_WAIT_SQL,
  supported: false,
  reason: 'OceanBase（MySQL 模式）无 performance_schema.data_lock_waits 表。可改用 gv$ 系列视图查看锁等待。',
}

const DEADLOCK_SUPPORTED: LockHistoryCapability = {
  sql: DEADLOCK_SQL,
  supported: true,
  reason: null,
}

const TIDB_DEADLOCKS: LockHistoryCapability = {
  sql: DEADLOCK_SQL,
  supported: false,
  reason: 'TiDB 不支持 SHOW ENGINE INNODB STATUS。可查询 information_schema.DEADLOCKS / CLUSTER_DEADLOCKS 获取死锁信息。',
}

const OCEANBASE_DEADLOCKS: LockHistoryCapability = {
  sql: DEADLOCK_SQL,
  supported: false,
  reason: 'OceanBase 不支持 SHOW ENGINE INNODB STATUS（无 InnoDB 引擎）。',
}

export function selectLockHistoryStrategy(connType?: string): LockHistoryStrategy {
  let lockWaits: LockHistoryCapability
  switch (connType) {
    case 'mariadb':
      lockWaits = MARIADB_LOCK_WAITS
      break
    case 'tidb':
      lockWaits = TIDB_LOCK_WAITS
      break
    case 'oceanBase':
      lockWaits = OCEANBASE_LOCK_WAITS
      break
    case 'local':
    case 'ssh':
    case 'mysql':
    case 'postgres':
    case 'sqlite':
    case 'redis':
    case 'kingBase':
    case 'openGauss':
    case 'clickHouse':
    case 'mongodb':
    case 'duckdb':
    case 'sqlServer':
    case 'oracle':
    default:
      lockWaits = LOCK_WAITS_SUPPORTED
  }

  let deadlocks: LockHistoryCapability
  switch (connType) {
    case 'tidb':
      deadlocks = TIDB_DEADLOCKS
      break
    case 'oceanBase':
      deadlocks = OCEANBASE_DEADLOCKS
      break
    case 'local':
    case 'ssh':
    case 'mysql':
    case 'postgres':
    case 'sqlite':
    case 'redis':
    case 'mariadb':
    case 'kingBase':
    case 'openGauss':
    case 'clickHouse':
    case 'mongodb':
    case 'duckdb':
    case 'sqlServer':
    case 'oracle':
    default:
      deadlocks = DEADLOCK_SUPPORTED
  }

  return { lockWaits, deadlocks }
}
