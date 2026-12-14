import type { ConnType } from '../../types'
import { isMysqlFamily, isPgFamily, qid, sqlServerRename, tableRef } from '../../utils/sqlDialect.ts'

export interface SchemaTreeRenameInput {
  schema: string
  table: string
  newName: string
  ssSchema?: string
}

export interface SchemaTreeStrategy {
  readonly connType: ConnType
  readonly supportsRoutineDefinitionPreview: boolean
  readonly supportsTableMaintenance: boolean
  readonly supportsOptimizeTable: boolean
  readonly supportsCollationQuery: boolean
  newQuerySessionSql(schema: string): string | undefined
  tableQueryPreview(name: string, schema: string, ssSchema?: string): string
  routineDefinitionPreview(kind: 'function' | 'procedure', name: string): string | null
  optimizeTableSql(schema: string, table: string, ssSchema?: string): string | null
  analyzeTableSql(schema: string, table: string, ssSchema?: string): string | null
  checkTableSql(schema: string, table: string, ssSchema?: string): string | null
  showCollationQuery(charset: string): string | null
  createDatabase(name: string, charset: string, collation: string): string
  dropDatabase(name: string): string
  renameTable(input: SchemaTreeRenameInput): string
  truncateTable(schema: string, table: string, ssSchema?: string): string
  dropTable(schema: string, table: string, isView: boolean, ssSchema?: string): string
}

function createStrategy(connType: ConnType): SchemaTreeStrategy {
  const mysqlFamily = isMysqlFamily(connType)
  const supportsOptimizeTable = mysqlFamily && connType !== 'tidb'

  return {
    connType,
    supportsRoutineDefinitionPreview: mysqlFamily,
    supportsTableMaintenance: mysqlFamily,
    supportsOptimizeTable,
    supportsCollationQuery: mysqlFamily,
    newQuerySessionSql(schema) {
      return mysqlFamily
        ? `USE ${qid(connType, schema)};`
        : isPgFamily(connType)
          ? `SET search_path TO ${qid(connType, schema)};`
          : undefined
    },
    tableQueryPreview(name, _schema, ssSchema) {
      const ref = connType === 'sqlServer' && ssSchema
        ? `${qid(connType, ssSchema)}.${qid(connType, name)}`
        : qid(connType, name)
      return connType === 'oracle'
        ? `SELECT * FROM ${ref} FETCH FIRST 100 ROWS ONLY;`
        : connType === 'sqlServer'
          ? `SELECT TOP 100 * FROM ${ref};`
          : `SELECT * FROM ${ref} LIMIT 100;`
    },
    routineDefinitionPreview(kind, name) {
      if (!mysqlFamily) return null
      return `SHOW CREATE ${kind === 'function' ? 'FUNCTION' : 'PROCEDURE'} ${qid(connType, name)};`
    },
    optimizeTableSql(schema, table, ssSchema) {
      if (!supportsOptimizeTable) return null
      return `OPTIMIZE TABLE ${tableRef(connType, schema, table, ssSchema)};`
    },
    analyzeTableSql(schema, table, ssSchema) {
      if (!mysqlFamily) return null
      return `ANALYZE TABLE ${tableRef(connType, schema, table, ssSchema)};`
    },
    checkTableSql(schema, table, ssSchema) {
      if (!mysqlFamily) return null
      const statement = connType === 'tidb' ? 'ADMIN CHECK TABLE' : 'CHECK TABLE'
      return `${statement} ${tableRef(connType, schema, table, ssSchema)};`
    },
    showCollationQuery(charset) {
      if (!mysqlFamily) return null
      return `SHOW COLLATION WHERE Charset = '${charset.replace(/'/g, "''")}'`
    },
    createDatabase(name, charset, collation) {
      return mysqlFamily
        ? `CREATE DATABASE ${qid(connType, name)} DEFAULT CHARACTER SET ${charset}${collation ? ` COLLATE ${collation}` : ''}`
        : `CREATE DATABASE ${qid(connType, name)}`
    },
    dropDatabase(name) {
      return `DROP DATABASE ${qid(connType, name)}`
    },
    renameTable({ schema, table, newName, ssSchema }) {
      const fromRef = tableRef(connType, schema, table)
      return mysqlFamily
        ? `RENAME TABLE ${fromRef} TO ${tableRef(connType, schema, newName)}`
        : connType === 'oracle'
          ? `RENAME ${qid(connType, table)} TO ${qid(connType, newName)}`
          : connType === 'sqlServer'
            ? sqlServerRename(schema, table, newName, undefined, ssSchema)
            : `ALTER TABLE ${fromRef} RENAME TO ${qid(connType, newName)}`
    },
    truncateTable(schema, table, ssSchema) {
      const ref = tableRef(connType, schema, table, ssSchema)
      return connType === 'sqlite' ? `DELETE FROM ${ref}` : `TRUNCATE TABLE ${ref}`
    },
    dropTable(schema, table, isView, ssSchema) {
      const ref = tableRef(connType, schema, table, ssSchema)
      return isView ? `DROP VIEW ${ref}` : `DROP TABLE ${ref}`
    },
  }
}

export function selectSchemaTreeStrategy(connType: ConnType): SchemaTreeStrategy {
  switch (connType) {
    case 'mysql':
    case 'mariadb':
    case 'tidb':
    case 'oceanBase':
      return createStrategy(connType)
    case 'sqlServer':
    case 'oracle':
    case 'sqlite':
    case 'postgres':
    case 'kingBase':
    case 'openGauss':
    case 'duckdb':
    case 'clickHouse':
    case 'redis':
    case 'mongodb':
    case 'local':
    case 'ssh':
      return createStrategy(connType)
    default: {
      const unreachable: never = connType
      return unreachable
    }
  }
}
