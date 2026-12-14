import type { ConnType } from '../../types'
import { qid, sqlStr } from '../../utils/sqlDialect.ts'

export interface OptimizerStrategy {
  connType: ConnType
  supported: boolean
  switchesQuery: () => string
  histogramQuery: (schema: string) => string
  applySwitchSql: (value: string, persist: boolean) => string
  analyzeTarget: (schema: string, table: string) => string
  analyzeSql: (target: string) => string
}

function unsupported(connType: ConnType): OptimizerStrategy {
  const fail = (): never => { throw new Error(`优化器治理不支持连接类型: ${connType}`) }
  return {
    connType, supported: false,
    switchesQuery: fail, histogramQuery: fail, applySwitchSql: fail,
    analyzeTarget: fail, analyzeSql: fail,
  }
}

const mariaDb: OptimizerStrategy = {
  connType: 'mariadb',
  supported: true,
  switchesQuery: () => 'SELECT @@optimizer_switch',
  histogramQuery: schema => `SELECT db_name, table_name, column_name, \
                     nulls_ratio, avg_length, \
                     avg_frequency, hist_type \
              FROM mysql.column_stats \
              WHERE db_name = ${sqlStr(schema)} \
              ORDER BY table_name, column_name \
              LIMIT 200`,
  applySwitchSql: (value, persist) => `SET ${persist ? 'GLOBAL' : 'SESSION'} optimizer_switch='${value}'`,
  analyzeTarget: (schema, table) => `${qid('mariadb', schema)}.${qid('mariadb', table)}`,
  analyzeSql: target => `ANALYZE TABLE ${target} PERSISTENT FOR ALL`,
}

const STRATEGIES: Record<ConnType, OptimizerStrategy> = {
  local: unsupported('local'),
  ssh: unsupported('ssh'),
  mysql: unsupported('mysql'),
  postgres: unsupported('postgres'),
  sqlite: unsupported('sqlite'),
  redis: unsupported('redis'),
  tidb: unsupported('tidb'),
  oceanBase: unsupported('oceanBase'),
  mariadb: mariaDb,
  kingBase: unsupported('kingBase'),
  openGauss: unsupported('openGauss'),
  clickHouse: unsupported('clickHouse'),
  mongodb: unsupported('mongodb'),
  duckdb: unsupported('duckdb'),
  sqlServer: unsupported('sqlServer'),
  oracle: unsupported('oracle'),
}

export function selectOptimizerStrategy(connType: ConnType): OptimizerStrategy {
  return STRATEGIES[connType]
}
