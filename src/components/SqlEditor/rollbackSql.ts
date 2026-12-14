import type { CellUpdate } from './stagedCellUpdates.ts'
import { selectResultSqlStrategy } from './resultSqlStrategy.ts'

export function rollbackScalarLiteral(connType: string, value: string | null): string {
  return selectResultSqlStrategy(connType).rollbackLiteral(value)
}

export function requireRollbackScalarType(column: string, columnTypes: Record<string, string>) {
  const type = (columnTypes[column] ?? '').toLowerCase()
  if (!type || /(blob|binary|bytea|raw|image|geometry|geography|point|polygon|linestring|bit|array|interval)/.test(type)) {
    throw new Error(`无法生成可靠回滚 SQL：${column} 缺少标量类型或属于二进制/特殊类型`)
  }
}

export function buildRollbackUpdates(
  connType: string, table: string, columns: readonly string[], pkColumns: readonly string[],
  columnTypes: Record<string, string>, updates: readonly CellUpdate[],
): string[] {
  const grouped = new Map<number, CellUpdate[]>()
  for (const update of updates) {
    const row = grouped.get(update.absRow) ?? []
    row.push(update)
    grouped.set(update.absRow, row)
  }
  return [...grouped.values()].reverse().map(row => {
    const assignments = row.map(update => {
      const column = columns[update.col]
      requireRollbackScalarType(column, columnTypes)
      return { column, literal: rollbackScalarLiteral(connType, update.oldVal) }
    })
    if (!pkColumns.length) throw new Error('无法生成可靠回滚 SQL：缺少主键')
    const predicates = pkColumns.map((pk, index) => {
      requireRollbackScalarType(pk, columnTypes)
      const changed = row.find(update => columns[update.col] === pk)
      const value = changed ? changed.newVal : row[0].pkValues[index]
      if (value === undefined) throw new Error('无法生成可靠回滚 SQL：主键不完整')
      return { column: pk, literal: value === null ? null : rollbackScalarLiteral(connType, value) }
    })
    return selectResultSqlStrategy(connType).buildRollbackUpdateSql(table, assignments, predicates)
  })
}
