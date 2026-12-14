import type { ConnType } from '../../types'

export type TravelMode = 'AS_OF' | 'BETWEEN' | 'FROM_TO' | 'ALL'

export interface TimeravelSqlInput {
  schema: string
  table: string
  mode: TravelMode
  columns: string
  whereClause: string
  asOf: string
  fromTs: string
  toTs: string
}

export interface TimeravelStrategy {
  connType: ConnType
  supported: boolean
  buildPreview: (input: TimeravelSqlInput) => string
  buildDeleteHistory: (schema: string, table: string, beforeTs: string) => string
}

function unsupported(connType: ConnType): TimeravelStrategy {
  const fail = (): never => { throw new Error(`时间旅行查询不支持连接类型: ${connType}`) }
  return { connType, supported: false, buildPreview: fail, buildDeleteHistory: fail }
}

const mariaDb: TimeravelStrategy = {
  connType: 'mariadb',
  supported: true,
  buildPreview: ({ schema, table, mode, columns, whereClause, asOf, fromTs, toTs }) => {
    if (!table.trim()) return '-- 请先填写表名'
    const tableRef = schema ? `\`${schema}\`.\`${table}\`` : `\`${table}\``
    const wherePart = whereClause.trim() ? ` WHERE ${whereClause.trim()}` : ''
    switch (mode) {
      case 'AS_OF':
        return `SELECT ${columns}\nFROM ${tableRef} FOR SYSTEM_TIME AS OF TIMESTAMP '${asOf}'${wherePart};`
      case 'BETWEEN':
        return `SELECT ${columns}\nFROM ${tableRef} FOR SYSTEM_TIME BETWEEN TIMESTAMP '${fromTs}' AND TIMESTAMP '${toTs}'${wherePart};`
      case 'FROM_TO':
        return `SELECT ${columns}\nFROM ${tableRef} FOR SYSTEM_TIME FROM TIMESTAMP '${fromTs}' TO TIMESTAMP '${toTs}'${wherePart};`
      case 'ALL':
        return `SELECT ${columns}\nFROM ${tableRef} FOR SYSTEM_TIME ALL${wherePart};`
    }
  },
  buildDeleteHistory: (schema, table, beforeTs) => {
    const tableRef = schema ? `\`${schema}\`.\`${table}\`` : `\`${table}\``
    return `DELETE HISTORY FROM ${tableRef} BEFORE SYSTEM_TIME TIMESTAMP '${beforeTs}'`
  },
}

const STRATEGIES: Record<ConnType, TimeravelStrategy> = {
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

export function selectTimeravelStrategy(connType: ConnType): TimeravelStrategy {
  return STRATEGIES[connType]
}
