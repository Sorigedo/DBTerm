import type { ConnType } from '../../types'
import { qid, sqlStr, tableRef as dialectTableRef } from '../../utils/sqlDialect.ts'

export type ResultSqlChange =
  | { type: 'insert'; row: (string | null)[] }
  | { type: 'delete'; pkValues: (string | null)[] }
  | { type: 'update'; col: number; newVal: string | null; pkValues: (string | null)[] }

export interface RollbackAssignment {
  column: string
  literal: string
}

export interface RollbackPredicate {
  column: string
  literal: string | null
}

export interface ResultSqlStrategy {
  quoteIdentifier(identifier: string): string
  tableRef(schema: string, table: string): string
  valueLiteral(value: string | null): string
  rollbackLiteral(value: string | null): string
  buildChangeSql(
    change: ResultSqlChange,
    columns: readonly string[],
    schema: string,
    table: string,
    pkColumns: readonly string[],
  ): string
  buildInsertSql(tableRef: string, columns: readonly string[], values: readonly (string | null)[], rollbackValues?: boolean): string
  buildExportInsertSql(table: string, columns: readonly string[], rows: readonly (readonly (string | null)[])[]): string
  buildRollbackUpdateSql(table: string, assignments: readonly RollbackAssignment[], predicates: readonly RollbackPredicate[]): string
}

function quoteIdentifier(connType: ConnType | string, identifier: string): string {
  return qid(connType, identifier)
}

function tableRef(connType: ConnType | string, schema: string, table: string): string {
  return dialectTableRef(connType, schema, table)
}

function valueLiteral(value: string | null): string {
  if (value === null) return 'NULL'
  if (/^-?\d+(\.\d+)?$/.test(value)) return value
  return sqlStr(value)
}

function rollbackLiteral(connType: ConnType | string, value: string | null): string {
  if (value === null) return 'NULL'
  if (['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(connType)) {
    const hex = Array.from(new TextEncoder().encode(value), byte => byte.toString(16).padStart(2, '0')).join('')
    return `CONVERT(X'${hex}' USING utf8mb4)`
  }
  const quoted = value.split("'").join("''")
  if (['postgres', 'kingBase', 'openGauss'].includes(connType)) {
    if (value.includes(String.fromCharCode(0))) throw new Error('无法生成可靠回滚 SQL：文本包含零字节')
    return `E'${quoted.split(String.fromCharCode(92)).join(String.fromCharCode(92, 92))}'`
  }
  return `${connType === 'sqlServer' ? 'N' : ''}'${quoted}'`
}

function buildInsertSql(
  connType: ConnType | string,
  table: string,
  columns: readonly string[],
  values: readonly (string | null)[],
  rollbackValues = false,
): string {
  const columnList = columns.map(column => quoteIdentifier(connType, column)).join(', ')
  const literal = rollbackValues ? (value: string | null) => rollbackLiteral(connType, value) : valueLiteral
  return `INSERT INTO ${table} (${columnList}) VALUES (${values.map(literal).join(', ')});`
}

function buildChangeSql(
  connType: ConnType | string,
  change: ResultSqlChange,
  columns: readonly string[],
  schema: string,
  table: string,
  pkColumns: readonly string[],
): string {
  const target = tableRef(connType, schema, table)
  if (change.type === 'insert') return buildInsertSql(connType, target, columns, change.row)
  const where = pkColumns
    .map((column, index) => `${quoteIdentifier(connType, column)}=${valueLiteral(change.pkValues[index])}`)
    .join(' AND ')
  if (change.type === 'delete') return `DELETE FROM ${target} WHERE ${where};`
  return `UPDATE ${target} SET ${quoteIdentifier(connType, columns[change.col])}=${valueLiteral(change.newVal)} WHERE ${where};`
}

function buildExportInsertSql(table: string, columns: readonly string[], rows: readonly (readonly (string | null)[])[]): string {
  return rows.map(row => `INSERT INTO ${table} (${columns.join(', ')}) VALUES (${row.map(valueLiteral).join(', ')});`).join('\n')
}

function buildRollbackUpdateSql(
  connType: ConnType | string,
  table: string,
  assignments: readonly RollbackAssignment[],
  predicates: readonly RollbackPredicate[],
): string {
  const sets = assignments.map(({ column, literal }) => `${quoteIdentifier(connType, column)} = ${literal}`)
  const where = predicates.map(({ column, literal }) => literal === null
    ? `${quoteIdentifier(connType, column)} IS NULL`
    : `${quoteIdentifier(connType, column)} = ${literal}`)
  return `UPDATE ${table} SET ${sets.join(', ')} WHERE ${where.join(' AND ')};`
}

function createStrategy(connType: ConnType | string): ResultSqlStrategy {
  return {
    quoteIdentifier: identifier => quoteIdentifier(connType, identifier),
    tableRef: (schema, table) => tableRef(connType, schema, table),
    valueLiteral,
    rollbackLiteral: value => rollbackLiteral(connType, value),
    buildChangeSql: (change, columns, schema, table, pkColumns) => buildChangeSql(connType, change, columns, schema, table, pkColumns),
    buildInsertSql: (target, columns, values, rollbackValues = false) => buildInsertSql(connType, target, columns, values, rollbackValues),
    buildExportInsertSql,
    buildRollbackUpdateSql: (target, assignments, predicates) => buildRollbackUpdateSql(connType, target, assignments, predicates),
  }
}

const STRATEGIES: Record<ConnType, ResultSqlStrategy> = {
  local: createStrategy('local'),
  ssh: createStrategy('ssh'),
  mysql: createStrategy('mysql'),
  postgres: createStrategy('postgres'),
  sqlite: createStrategy('sqlite'),
  redis: createStrategy('redis'),
  tidb: createStrategy('tidb'),
  oceanBase: createStrategy('oceanBase'),
  mariadb: createStrategy('mariadb'),
  kingBase: createStrategy('kingBase'),
  openGauss: createStrategy('openGauss'),
  clickHouse: createStrategy('clickHouse'),
  mongodb: createStrategy('mongodb'),
  duckdb: createStrategy('duckdb'),
  sqlServer: createStrategy('sqlServer'),
  oracle: createStrategy('oracle'),
}

const FALLBACK = createStrategy('legacy-db')

export function selectResultSqlStrategy(connType: ConnType | string): ResultSqlStrategy {
  return STRATEGIES[connType as ConnType] ?? FALLBACK
}
