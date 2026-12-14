import type { ConnType } from '../../types'

export interface ProcessListStrategy {
  connType: ConnType | undefined
  supportsShowExplain: boolean
  showExplainSql: (pid: number) => string
}

function unsupported(connType: ConnType | undefined): ProcessListStrategy {
  const label = connType ?? '未知'
  const fail = (): never => { throw new Error(`SHOW EXPLAIN 不支持连接类型: ${label}`) }
  return { connType, supportsShowExplain: false, showExplainSql: fail }
}

const mariaDb: ProcessListStrategy = {
  connType: 'mariadb',
  supportsShowExplain: true,
  showExplainSql: pid => `SHOW EXPLAIN FOR ${pid}`,
}

const STRATEGIES: Record<ConnType, ProcessListStrategy> = {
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

export function selectProcessListStrategy(connType?: ConnType): ProcessListStrategy {
  return connType ? STRATEGIES[connType] : unsupported(undefined)
}
