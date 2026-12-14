import type { ConnType } from '../../types'

export interface SchemaHistoryVersions {
  userVersionBefore: number
  userVersionAfter: number
}

export function schemaHistorySnapshotQuery(connType: ConnType): string | null {
  switch (connType) {
    case 'sqlite':
      return 'PRAGMA user_version'
    case 'local':
    case 'ssh':
    case 'mysql':
    case 'postgres':
    case 'redis':
    case 'tidb':
    case 'oceanBase':
    case 'mariadb':
    case 'kingBase':
    case 'openGauss':
    case 'clickHouse':
    case 'mongodb':
    case 'duckdb':
    case 'sqlServer':
    case 'oracle':
      return null
    default: {
      const unreachable: never = connType
      return unreachable
    }
  }
}

export function schemaHistoryVersions(
  connType: ConnType,
  rows?: (string | null)[][],
): SchemaHistoryVersions | null {
  switch (connType) {
    case 'sqlite':
      return {
        userVersionBefore: 0,
        userVersionAfter: Number(rows?.[0]?.[0] ?? 0),
      }
    case 'duckdb':
      return { userVersionBefore: 0, userVersionAfter: 0 }
    case 'local':
    case 'ssh':
    case 'mysql':
    case 'postgres':
    case 'redis':
    case 'tidb':
    case 'oceanBase':
    case 'mariadb':
    case 'kingBase':
    case 'openGauss':
    case 'clickHouse':
    case 'mongodb':
    case 'sqlServer':
    case 'oracle':
      return null
    default: {
      const unreachable: never = connType
      return unreachable
    }
  }
}
