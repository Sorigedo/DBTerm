export interface LockAnalysisStrategy {
  primarySql: string
  sourceLabel: string
  metadataLock: {
    sql: string
    title: string
    pluginMissing: string
  } | null
}

const POSTGRES_SQL = `SELECT \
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

const INNODB_SQL = `SELECT \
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

const MARIA_METADATA_LOCK = {
  sql: 'SELECT THREAD_ID, OBJECT_TYPE, OBJECT_SCHEMA, OBJECT_NAME, LOCK_TYPE, LOCK_DURATION FROM information_schema.METADATA_LOCK_INFO LIMIT 50',
  title: '元数据锁（MDL）',
  pluginMissing: '插件未启用 — 执行 INSTALL SONAME \'metadata_lock_info\' 后刷新',
}

const POSTGRES_STRATEGY: LockAnalysisStrategy = {
  primarySql: POSTGRES_SQL,
  sourceLabel: '来源: pg_locks + pg_stat_activity',
  metadataLock: null,
}

const INNODB_STRATEGY: LockAnalysisStrategy = {
  primarySql: INNODB_SQL,
  sourceLabel: '来源: INNODB_TRX / INNODB_LOCK_WAITS',
  metadataLock: null,
}

const MARIA_STRATEGY: LockAnalysisStrategy = {
  primarySql: INNODB_SQL,
  sourceLabel: '来源: INNODB_TRX + METADATA_LOCK_INFO',
  metadataLock: MARIA_METADATA_LOCK,
}

export function selectLockAnalysisStrategy(connType: string): LockAnalysisStrategy {
  switch (connType) {
    case 'postgres':
    case 'kingBase':
    case 'openGauss':
      return POSTGRES_STRATEGY
    case 'mariadb':
      return MARIA_STRATEGY
    case 'local':
    case 'ssh':
    case 'mysql':
    case 'sqlite':
    case 'redis':
    case 'tidb':
    case 'oceanBase':
    case 'clickHouse':
    case 'mongodb':
    case 'duckdb':
    case 'sqlServer':
    case 'oracle':
    default:
      return INNODB_STRATEGY
  }
}
