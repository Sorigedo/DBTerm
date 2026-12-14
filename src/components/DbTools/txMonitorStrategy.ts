import type { ConnType } from '../../types'

export interface TxEntry {
  pid: string
  user: string
  db: string
  startTime: string
  elapsed: number
  state: string
  info: string
  lockWait: boolean
}

export interface TxMonitorStrategy {
  sql: string
  mapRows: (rows: (string | null)[][]) => TxEntry[]
}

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

const MAP_TX_ROWS: TxMonitorStrategy['mapRows'] = rows => rows.map(row => ({
  pid: String(row[0] ?? ''),
  user: String(row[1] ?? ''),
  db: String(row[2] ?? ''),
  startTime: String(row[3] ?? ''),
  elapsed: Number(row[4]) || 0,
  state: String(row[5] ?? ''),
  info: String(row[6] ?? ''),
  lockWait: row[7] === 'true' || row[7] === '1',
}))

const SQL_BY_TYPE: Record<ConnType, string> = {
  local: MYSQL_SQL,
  ssh: MYSQL_SQL,
  mysql: MYSQL_SQL,
  postgres: POSTGRES_SQL,
  sqlite: MYSQL_SQL,
  redis: MYSQL_SQL,
  tidb: MYSQL_SQL,
  oceanBase: MYSQL_SQL,
  mariadb: MYSQL_SQL,
  kingBase: POSTGRES_SQL,
  openGauss: POSTGRES_SQL,
  clickHouse: MYSQL_SQL,
  mongodb: MYSQL_SQL,
  duckdb: MYSQL_SQL,
  sqlServer: MYSQL_SQL,
  oracle: MYSQL_SQL,
}

export function selectTxMonitorStrategy(connType?: ConnType | string): TxMonitorStrategy {
  return { sql: connType ? SQL_BY_TYPE[connType as ConnType] ?? MYSQL_SQL : MYSQL_SQL, mapRows: MAP_TX_ROWS }
}
