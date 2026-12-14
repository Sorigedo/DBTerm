import type { ConnType } from '../../types'
import { previewSelect, qid, supportsShowStatements, tableRef } from '../../utils/sqlDialect.ts'

export type SchemaBrowserObjectKind = 'table' | 'view' | 'function' | 'procedure'

export interface SchemaBrowserStrategy {
  readonly connType: ConnType
  tablePreview(name: string): string
  columnDetailSql(schema: string, table: string): string | null
  routineCallPreview(kind: 'function' | 'procedure', name: string): string
  routineDefinitionPreview(kind: 'function' | 'procedure', name: string): string | null
  dropObject(kind: SchemaBrowserObjectKind, schema: string, name: string): string | null
}

function createStrategy(connType: ConnType): SchemaBrowserStrategy {
  return {
    connType,
    tablePreview(name) {
      return `${previewSelect(connType, qid(connType, name), 100)};`
    },
    columnDetailSql(schema, table) {
      if (!supportsShowStatements(connType)) return null
      return `SHOW FULL COLUMNS FROM ${tableRef(connType, schema, table)}`
    },
    routineCallPreview(kind, name) {
      const ref = qid(connType, name)
      return kind === 'function' ? `SELECT ${ref}();` : `CALL ${ref}();`
    },
    routineDefinitionPreview(kind, name) {
      if (!supportsShowStatements(connType)) return null
      return `SHOW CREATE ${kind === 'function' ? 'FUNCTION' : 'PROCEDURE'} ${qid(connType, name)};`
    },
    dropObject(kind, schema, name) {
      if (kind === 'table') return null
      const ref = tableRef(connType, schema, name)
      if (kind === 'view') return `DROP VIEW ${ref};`
      if (kind === 'function') return `DROP FUNCTION ${ref};`
      return `DROP PROCEDURE ${ref};`
    },
  }
}

export function selectSchemaBrowserStrategy(connType: ConnType): SchemaBrowserStrategy {
  switch (connType) {
    case 'mysql':
    case 'postgres':
    case 'sqlite':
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
    case 'local':
    case 'ssh':
      return createStrategy(connType)
    default: {
      const unreachable: never = connType
      return unreachable
    }
  }
}
