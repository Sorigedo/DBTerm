import type { ConnType } from '../../types'
import {
  autoIncrementColumn, dialectFamily, isMysqlFamily, qid, sqlStr, supportsCommentOn,
  supportsInlineComment, supportsTableOptions, supportsUnsigned, tableRef,
} from '../../utils/sqlDialect.ts'
import {
  buildIndexAlterStatements, buildMysqlTableOptionClauses, validateMysqlExistingIndexEdits,
  type IndexSpec,
} from './createTableSql.ts'
import { mysqlColumnDefinition } from './mysqlColumnDefinitionDetails.ts'
import { editMysqlColumnDefinition, mysqlColumnPositionClause } from './mysqlColumnEdit.ts'
import { buildSqlServerColumnAlter } from './sqlServerColumnEdit.ts'
import { buildPgColumnAlter } from './pgColumnEdit.ts'
import { buildForeignKeyAlterStatements, type ForeignKeySpec } from './tableForeignKeyEdit.ts'
import { buildMysqlTriggerEdits, type StructureStatement, type TriggerSpec } from './tableTriggerEdit.ts'
import { parseIndexKeyParts } from './indexKeyParts.ts'

export type CreateTableWizardDefaultType = 'none' | 'null' | 'empty' | 'timestamp' | 'timestamp_update' | 'zero' | 'custom'

export interface CreateTableWizardColumn {
  _id: string
  name: string
  baseType: string
  length: string
  unsigned: boolean
  nullable: boolean
  primaryKey: boolean
  autoIncrement: boolean
  defaultType: CreateTableWizardDefaultType
  defaultValue: string
  comment: string
  collation: string
}

export type CreateTableWizardIndex = IndexSpec & { _id: string; keyParts?: string[] }
export type CreateTableWizardForeignKey = ForeignKeySpec
export type CreateTableWizardTrigger = TriggerSpec

export const NUMERIC_TYPES = new Set([
  'INT', 'INTEGER', 'BIGINT', 'TINYINT', 'SMALLINT', 'MEDIUMINT', 'HUGEINT',
  'DECIMAL', 'NUMERIC', 'FLOAT', 'DOUBLE', 'DOUBLE PRECISION', 'REAL', 'BIT', 'MONEY',
])
const supportsRowFormat = (connType: ConnType) => connType === 'mysql' || connType === 'mariadb'

function normalizePositiveInt(raw: string): string | null {
  const value = raw.trim()
  if (!/^\d+$/.test(value)) return null
  const number = Number(value)
  if (!Number.isSafeInteger(number) || number < 1) return null
  return String(number)
}

function colType(column: CreateTableWizardColumn, connType: ConnType): string {
  let type = column.baseType
  if (column.length.trim()) type += `(${column.length.trim()})`
  if (column.unsigned && NUMERIC_TYPES.has(column.baseType) && supportsUnsigned(connType)) type += ' UNSIGNED'
  return type
}

function columnDef(column: CreateTableWizardColumn, connType: ConnType): string {
  const family = dialectFamily(connType)
  let typeSql = colType(column, connType)
  let trailingAuto = ''
  let inlinePk = false
  if (column.autoIncrement && NUMERIC_TYPES.has(column.baseType)) {
    const auto = autoIncrementColumn(connType, column.baseType)
    typeSql = auto.typeSql
    trailingAuto = auto.trailing
    inlinePk = auto.inlinePk
  }
  let definition = `${qid(connType, column.name.trim())} ${typeSql}`
  if (family === 'mysql' && column.collation) definition += ` COLLATE ${column.collation}`
  if (inlinePk) return `${definition} PRIMARY KEY AUTOINCREMENT`
  if (!column.nullable || column.primaryKey) definition += ' NOT NULL'
  if (trailingAuto) definition += ` ${trailingAuto}`
  if (column.defaultType === 'null') definition += ' DEFAULT NULL'
  else if (column.defaultType === 'empty') definition += " DEFAULT ''"
  else if (column.defaultType === 'timestamp') definition += ' DEFAULT CURRENT_TIMESTAMP'
  else if (column.defaultType === 'timestamp_update') definition += family === 'mysql'
    ? ' DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP'
    : ' DEFAULT CURRENT_TIMESTAMP'
  else if (column.defaultType === 'zero') definition += ' DEFAULT 0'
  else if (column.defaultType === 'custom' && column.defaultValue.trim()) {
    const value = column.defaultValue.trim()
    const raw = /^(CURRENT_TIMESTAMP|NULL|TRUE|FALSE)$/i.test(value) || /^-?\d+(\.\d+)?$/.test(value)
    definition += ` DEFAULT ${raw ? value : sqlStr(value)}`
  }
  if (column.comment && supportsInlineComment(connType)) definition += ` COMMENT ${sqlStr(column.comment)}`
  return definition
}

function commentStatements(connType: ConnType, ref: string, tableComment: string, columns: CreateTableWizardColumn[]): string[] {
  if (!supportsCommentOn(connType)) return []
  const statements: string[] = []
  if (tableComment) statements.push(`COMMENT ON TABLE ${ref} IS ${sqlStr(tableComment)};`)
  for (const column of columns) {
    if (column.name.trim() && column.comment) {
      statements.push(`COMMENT ON COLUMN ${ref}.${qid(connType, column.name.trim())} IS ${sqlStr(column.comment)};`)
    }
  }
  return statements
}

export interface CreateTableSqlInput {
  schema: string; table: string; comment: string
  engine: string; charset: string; collation: string
  rowFormat: string; autoIncStart: string
  cols: CreateTableWizardColumn[]; indexes: CreateTableWizardIndex[]
  fkeys: CreateTableWizardForeignKey[]; triggers: CreateTableWizardTrigger[]
}

function buildCreateSql(connType: ConnType, opts: CreateTableSqlInput): string {
  const { schema, table, comment, engine, charset, collation, rowFormat, autoIncStart, cols, indexes, fkeys, triggers } = opts
  const family = dialectFamily(connType)
  const canUseRowFormat = supportsRowFormat(connType)
  const quote = (value: string) => qid(connType, value)
  const valid = cols.filter(column => column.name.trim())
  if (!table.trim()) return `-- 请填写表名（当前数据库：${schema}）`
  if (valid.length === 0) return '-- 请至少填写一个字段名'

  const lines = valid.map(column => `  ${columnDef(column, connType)}`)
  const primaryKeys = valid.filter(column => !(column.autoIncrement && family === 'sqlite' && NUMERIC_TYPES.has(column.baseType)) && column.primaryKey)
  if (primaryKeys.length > 0) lines.push(`  PRIMARY KEY (${primaryKeys.map(column => quote(column.name.trim())).join(', ')})`)

  const postIndexes: string[] = []
  const ref = tableRef(connType, schema, table.trim())
  for (const index of indexes) {
    const indexColumns = index.columns.split(',').map(value => value.trim()).filter(Boolean)
    if (indexColumns.length === 0 && !index.keyParts) continue
    const keySql = index.keyParts
      ? parseIndexKeyParts(index.keyParts.join(', '), connType).join(', ')
      : indexColumns.map(quote).join(', ')
    const indexName = index.name.trim() || (indexColumns.length ? `idx_${indexColumns.join('_')}` : 'idx_expression')
    if (family === 'mysql') {
      const keyword = index.method === 'FULLTEXT' ? 'FULLTEXT INDEX'
        : index.method === 'SPATIAL' ? 'SPATIAL INDEX'
          : index.unique ? 'UNIQUE KEY' : 'KEY'
      const using = index.method === 'HASH' ? ' USING HASH' : ''
      lines.push(`  ${keyword} ${quote(indexName)} (${keySql})${using}`)
    } else {
      const using = family === 'postgres' && index.method === 'HASH' ? ' USING HASH' : ''
      postIndexes.push(`CREATE ${index.unique ? 'UNIQUE ' : ''}INDEX ${quote(indexName)} ON ${ref}${using} (${keySql});`)
    }
  }

  for (const foreignKey of fkeys) {
    const localColumns = foreignKey.localCols.split(',').map(value => value.trim()).filter(Boolean)
    const referencedColumns = foreignKey.refCols.split(',').map(value => value.trim()).filter(Boolean)
    if (!foreignKey.refTable.trim() || localColumns.length === 0 || referencedColumns.length === 0) continue
    const name = foreignKey.name.trim() || `fk_${localColumns.join('_')}`
    lines.push(
      `  CONSTRAINT ${quote(name)} FOREIGN KEY (${localColumns.map(quote).join(', ')})` +
      ` REFERENCES ${quote(foreignKey.refTable.trim())} (${referencedColumns.map(quote).join(', ')})` +
      ` ON DELETE ${foreignKey.onDelete} ON UPDATE ${foreignKey.onUpdate}`,
    )
  }

  let sql = `CREATE TABLE ${ref} (\n${lines.join(',\n')}\n)`
  if (supportsTableOptions(connType)) {
    sql += ` ENGINE=${engine} DEFAULT CHARSET=${charset}`
    if (collation) sql += ` COLLATE=${collation}`
    if (canUseRowFormat && rowFormat && rowFormat !== 'DEFAULT') sql += ` ROW_FORMAT=${rowFormat}`
    const nextAutoIncrement = normalizePositiveInt(autoIncStart)
    if (nextAutoIncrement && nextAutoIncrement !== '1') sql += ` AUTO_INCREMENT=${nextAutoIncrement}`
    if (comment) sql += ` COMMENT=${sqlStr(comment)}`
  }
  sql += ';'
  for (const statement of postIndexes) sql += `\n${statement}`
  for (const statement of commentStatements(connType, ref, comment, valid)) sql += `\n${statement}`
  if (family === 'mysql') {
    for (const trigger of triggers) {
      if (!trigger.name.trim() || !trigger.body.trim()) continue
      sql += `\n\nCREATE TRIGGER ${quote(trigger.name.trim())} ${trigger.timing} ${trigger.event}\nON ${ref} FOR EACH ROW\n${trigger.body.trim()};`
    }
  }
  return sql
}

export interface CreateTableAlterSqlInput {
  schema: string; table: string; comment: string; ssSchema?: string
  engine: string; charset: string; collation: string; rowFormat: string; autoIncStart: string
  cols: CreateTableWizardColumn[]; origCols: CreateTableWizardColumn[]
  indexes: CreateTableWizardIndex[]; origIndexes: CreateTableWizardIndex[]
  origEngine: string; origCharset: string; origCollation: string; origRowFormat: string
  origAutoIncStart: string; origComment: string; tableOptionsLoaded: boolean; currentDdl: string
}

function buildAlterSql(connType: ConnType, opts: CreateTableAlterSqlInput): string {
  const {
    schema, table, comment, engine, charset, collation, rowFormat, autoIncStart, ssSchema,
    cols, origCols, indexes, origIndexes, origEngine, origCharset, origCollation, origRowFormat,
    origAutoIncStart, origComment, tableOptionsLoaded, currentDdl,
  } = opts
  const family = dialectFamily(connType)
  const canUseRowFormat = supportsRowFormat(connType)
  const valid = cols.filter(column => column.name.trim())
  if (valid.length === 0) return '-- 至少保留一个字段'
  const ref = tableRef(connType, schema, table, ssSchema)
  const originalById = new Map(origCols.map(column => [column._id, column]))
  const currentIds = new Set(valid.map(column => column._id))

  if (connType === 'sqlServer') {
    try {
      const statements = buildSqlServerColumnAlter({ schema, ssSchema, table, cols, origCols, currentDdl, comment, origComment })
      const indexStatements = buildIndexAlterStatements(connType, schema, table, indexes, origIndexes, ssSchema, currentDdl)
      statements.unshift(...indexStatements.filter(sql => sql.startsWith('DROP INDEX')))
      statements.push(...indexStatements.filter(sql => !sql.startsWith('DROP INDEX')))
      return statements.length ? statements.join('\n') : '-- 结构未发生变化'
    } catch (error) { return '-- ' + (error instanceof Error ? error.message : String(error)) }
  }

  if (family === 'postgres') {
    try {
      const statements = buildPgColumnAlter({ connType, schema, table, cols, origCols, currentDdl, comment, origComment })
      const indexStatements = buildIndexAlterStatements(connType, schema, table, indexes, origIndexes, ssSchema, currentDdl)
      statements.unshift(...indexStatements.filter(sql => sql.startsWith('DROP INDEX')))
      statements.push(...indexStatements.filter(sql => !sql.startsWith('DROP INDEX')))
      return statements.length ? statements.join('\n') : '-- 结构未发生变化'
    } catch (error) { return '-- ' + (error instanceof Error ? error.message : String(error)) }
  }

  if (family === 'mysql') {
    const indexError = validateMysqlExistingIndexEdits(indexes, origIndexes, currentDdl)
    if (indexError) return '-- ' + indexError
    const clauses: string[] = []
    if (cols.some(column => !column.name.trim())) return '-- 字段名不能为空，请填写名称或使用删除按钮'
    if (new Set(valid.map(column => column.name.trim().toLowerCase())).size !== valid.length) return '-- 字段名不能重复'
    const oldPrimary = origCols.filter(column => column.primaryKey).map(column => column._id)
    const newPrimary = valid.filter(column => column.primaryKey).map(column => column._id)
    const primaryChanged = oldPrimary.length !== newPrimary.length || oldPrimary.some(id => !newPrimary.includes(id))
    if (primaryChanged && oldPrimary.length) clauses.push('  DROP PRIMARY KEY')
    for (const original of origCols) if (!currentIds.has(original._id)) clauses.push('  DROP COLUMN ' + qid(connType, original.name.trim()))
    const order = origCols.filter(column => currentIds.has(column._id)).map(column => column._id)
    try {
      for (const [position, column] of valid.entries()) {
        const original = originalById.get(column._id)
        const oldPosition = order.indexOf(column._id)
        const moved = oldPosition !== position
        const suffix = moved ? mysqlColumnPositionClause(position, valid[position - 1]?.name.trim() ?? '') : ''
        const fields: (keyof CreateTableWizardColumn)[] = ['baseType', 'length', 'unsigned', 'nullable', 'primaryKey', 'autoIncrement', 'defaultType', 'defaultValue', 'comment', 'collation']
        if (!original) clauses.push('  ADD COLUMN ' + columnDef(column, connType) + suffix)
        else {
          const changed = fields.some(field => original[field] !== column[field])
          if (changed || moved) {
            const definition = mysqlColumnDefinition(currentDdl, original.name)
            if (!definition) return '-- 无法从原始 DDL 安全读取字段 ' + original.name
            const nextDefinition = editMysqlColumnDefinition(definition, original, column)
            clauses.push('  ' + (original.name !== column.name ? 'CHANGE COLUMN ' + qid(connType, original.name) + ' ' : 'MODIFY COLUMN ') + nextDefinition + suffix)
          } else if (original.name !== column.name) {
            clauses.push('  RENAME COLUMN ' + qid(connType, original.name) + ' TO ' + qid(connType, column.name.trim()))
          }
        }
        if (moved) {
          if (oldPosition >= 0) order.splice(oldPosition, 1)
          order.splice(position, 0, column._id)
        }
      }
    } catch (error) { return '-- ' + (error instanceof Error ? error.message : String(error)) }
    if (primaryChanged && newPrimary.length) {
      clauses.push('  ADD PRIMARY KEY (' + valid.filter(column => column.primaryKey).map(column => qid(connType, column.name.trim())).join(', ') + ')')
    }
    if (tableOptionsLoaded) {
      clauses.push(...buildMysqlTableOptionClauses({ loaded: true, engine, charset, collation, originalEngine: origEngine, originalCharset: origCharset, originalCollation: origCollation }))
      if (canUseRowFormat && rowFormat && rowFormat !== origRowFormat) clauses.push(`  ROW_FORMAT=${rowFormat}`)
      const hasAutoIncrement = valid.some(column => column.autoIncrement)
      if (hasAutoIncrement && autoIncStart.trim()) {
        const nextAutoIncrement = normalizePositiveInt(autoIncStart)
        if (!nextAutoIncrement) return '-- 自动递增值必须是大于等于 1 的整数'
        if (nextAutoIncrement !== origAutoIncStart) clauses.push(`  AUTO_INCREMENT=${nextAutoIncrement}`)
      }
      if (comment !== origComment) clauses.push(`  COMMENT=${sqlStr(comment)}`)
    }
    try {
      const indexStatements = buildIndexAlterStatements(connType, schema, table, indexes, origIndexes, ssSchema, currentDdl)
      clauses.unshift(...indexStatements.filter(sql => /^\s*DROP INDEX/.test(sql)))
      clauses.push(...indexStatements.filter(sql => !/^\s*DROP INDEX/.test(sql)))
    } catch (error) { return '-- ' + (error instanceof Error ? error.message : String(error)) }
    if (clauses.length === 0) return '-- 结构未发生变化'
    return `ALTER TABLE ${ref}\n${clauses.join(',\n')};`
  }

  const statements: string[] = []
  for (const original of origCols) {
    if (!currentIds.has(original._id)) statements.push(`ALTER TABLE ${ref} DROP COLUMN ${qid(connType, original.name.trim())};`)
  }
  for (const column of valid) {
    const original = originalById.get(column._id)
    if (!original) { statements.push(`ALTER TABLE ${ref} ADD COLUMN ${columnDef(column, connType)};`); continue }
    if (original.name.trim() !== column.name.trim()) {
      statements.push(`ALTER TABLE ${ref} RENAME COLUMN ${qid(connType, original.name.trim())} TO ${qid(connType, column.name.trim())};`)
    }
    if (colType(original, connType) !== colType(column, connType)) {
      if (family === 'sqlite') statements.push(`-- SQLite 不支持修改列「${column.name.trim()}」类型，请删除后重建该列或重建表`)
      else statements.push(`ALTER TABLE ${ref} ALTER COLUMN ${qid(connType, column.name.trim())} TYPE ${colType(column, connType)};`)
    }
    if (family !== 'sqlite' && original.nullable !== column.nullable && !column.primaryKey) {
      statements.push(`ALTER TABLE ${ref} ALTER COLUMN ${qid(connType, column.name.trim())} ${column.nullable ? 'DROP NOT NULL' : 'SET NOT NULL'};`)
    }
    if (supportsCommentOn(connType) && (original.comment || '') !== (column.comment || '')) {
      statements.push(`COMMENT ON COLUMN ${ref}.${qid(connType, column.name.trim())} IS ${column.comment ? sqlStr(column.comment) : 'NULL'};`)
    }
  }
  statements.push(...buildIndexAlterStatements(connType, schema, table, indexes, origIndexes, ssSchema, currentDdl))
  if (supportsCommentOn(connType) && comment !== origComment) {
    statements.push(`COMMENT ON TABLE ${ref} IS ${comment ? sqlStr(comment) : 'NULL'};`)
  }
  if (statements.length === 0) return '-- 结构未发生变化'
  return statements.join('\n')
}

export interface CreateTableStructureEditInput extends CreateTableAlterSqlInput {
  fkeys: CreateTableWizardForeignKey[]; origFkeys: CreateTableWizardForeignKey[]
  triggers: CreateTableWizardTrigger[]; origTriggers: CreateTableWizardTrigger[]
}

export interface CreateTableWizardStrategy {
  readonly connType: ConnType
  readonly route: CreateTableWizardRoute
  readonly metadata: MysqlCreateTableMetadataStrategy | null
  buildCreateSql(input: CreateTableSqlInput): string
  buildCreateStatements(input: CreateTableSqlInput): { sql: string; statements: StructureStatement[] }
  buildAlterSql(input: CreateTableAlterSqlInput): string
  buildStructureEditStatements(input: CreateTableStructureEditInput): StructureStatement[]
}

export interface MysqlCreateTableColumnMetadata {
  name: string; baseType: string; length: string; unsigned: boolean; nullable: boolean
  primaryKey: boolean; autoIncrement: boolean; defaultType: CreateTableWizardDefaultType
  defaultValue: string; comment: string; collation: string
}

export interface MysqlCreateTableMetadataStrategy {
  readonly charsetQuery: string
  readonly collationsQuery: string
  readonly enginesQuery: string
  buildColumnQuery(schema: string, table: string): string
  buildTableOptionsQuery(schema: string, table: string): string
  buildIndexQuery(schema: string, table: string): string
  buildCollationQuery(charset: string): string
  parseColumnRows(rows: (string | null)[][]): MysqlCreateTableColumnMetadata[]
  parseIndexRows(rows: (string | null)[][]): { name: string; columns: string; unique: boolean; indexType: string }[]
  parseCharsetRows(rows: (string | null)[][]): string[]
  parseCollationRows(rows: (string | null)[][]): { names: string[]; defaultName: string }
  parseEngineRows(rows: (string | null)[][]): string[]
  parseTableOptions(row: (string | null)[] | undefined): { engine: string; collation: string; rowFormat: string; autoIncrement: string; comment: string }
}

function mysqlEsc(value: string): string { return value.replace(/'/g, "''") }

function parseMysqlColumnType(raw: string): { baseType: string; length: string; unsigned: boolean } {
  const match = raw.match(/^(\w+)(?:\((.*)\))?(.*)$/)
  if (!match) return { baseType: raw.toUpperCase(), length: '', unsigned: false }
  return { baseType: match[1].toUpperCase(), length: match[2] ?? '', unsigned: /\bunsigned\b/i.test(match[3]) }
}

const mysqlCharsetPriority = ['utf8mb4', 'utf8mb3', 'utf8', 'gbk', 'gb18030', 'gb2312', 'big5', 'latin1', 'ascii', 'binary']

function createMysqlMetadataStrategy(): MysqlCreateTableMetadataStrategy {
  return {
    charsetQuery: 'SHOW CHARACTER SET',
    collationsQuery: 'SHOW COLLATION',
    enginesQuery: 'SHOW ENGINES',
    buildColumnQuery(schema, table) {
      return `SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), CAST(IS_NULLABLE AS CHAR), CAST(COLUMN_KEY AS CHAR), CAST(COLUMN_DEFAULT AS CHAR), CAST(EXTRA AS CHAR), CAST(COLUMN_COMMENT AS CHAR), CAST(COLLATION_NAME AS CHAR) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='${mysqlEsc(schema)}' AND TABLE_NAME='${mysqlEsc(table)}' ORDER BY ORDINAL_POSITION`
    },
    buildTableOptionsQuery(schema, table) {
      return `SELECT ENGINE, TABLE_COLLATION, ROW_FORMAT, AUTO_INCREMENT, TABLE_COMMENT FROM information_schema.TABLES WHERE TABLE_SCHEMA='${mysqlEsc(schema)}' AND TABLE_NAME='${mysqlEsc(table)}'`
    },
    buildIndexQuery(schema, table) {
      return `SELECT CAST(INDEX_NAME AS CHAR), CASE WHEN COUNT(*) = COUNT(COLUMN_NAME) AND COUNT(SUB_PART) = 0 THEN CAST(GROUP_CONCAT(COLUMN_NAME ORDER BY SEQ_IN_INDEX) AS CHAR) ELSE '' END, CAST(NON_UNIQUE = 0 AS SIGNED), CAST(INDEX_TYPE AS CHAR) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA='${mysqlEsc(schema)}' AND TABLE_NAME='${mysqlEsc(table)}' GROUP BY INDEX_NAME, NON_UNIQUE, INDEX_TYPE ORDER BY INDEX_NAME`
    },
    buildCollationQuery(charset) { return `SHOW COLLATION WHERE Charset = '${mysqlEsc(charset)}'` },
    parseColumnRows(rows) {
      return rows.map(row => {
        const name = String(row[0] ?? '')
        const type = String(row[1] ?? '')
        const nullable = String(row[2] ?? '').toUpperCase() === 'YES'
        const key = String(row[3] ?? '')
        const value = row[4]
        const extra = String(row[5] ?? '').toLowerCase()
        const comment = String(row[6] ?? '')
        const collation = String(row[7] ?? '')
        const { baseType, length, unsigned } = parseMysqlColumnType(type)
        const onUpdate = extra.includes('on update current_timestamp')
        let defaultType: CreateTableWizardDefaultType = 'none'
        let defaultValue = ''
        if (value === null || value === undefined) defaultType = onUpdate ? 'timestamp_update' : (nullable ? 'null' : 'none')
        else if (/^current_timestamp/i.test(String(value))) defaultType = onUpdate ? 'timestamp_update' : 'timestamp'
        else if (String(value) === '') defaultType = 'empty'
        else { defaultType = 'custom'; defaultValue = String(value) }
        return { name, baseType, length, unsigned, nullable, primaryKey: key === 'PRI', autoIncrement: extra.includes('auto_increment'), defaultType, defaultValue, comment, collation }
      })
    },
    parseIndexRows(rows) {
      return rows.map(row => ({ name: String(row[0] ?? ''), columns: String(row[1] ?? ''), unique: String(row[2]) === '1', indexType: String(row[3] ?? '') }))
    },
    parseCharsetRows(rows) {
      const names = rows.map(row => String(row[0] ?? '')).filter(Boolean)
      return [...mysqlCharsetPriority.filter(name => names.includes(name)), ...names.filter(name => !mysqlCharsetPriority.includes(name)).sort()]
    },
    parseCollationRows(rows) {
      return { names: [...new Set(rows.map(row => String(row[0] ?? '')).filter(Boolean))].sort(), defaultName: String(rows.find(row => row[3] === 'Yes')?.[0] ?? '') }
    },
    parseEngineRows(rows) {
      const supported = rows.filter(row => row[1] === 'DEFAULT' || row[1] === 'YES')
      const defaults = supported.filter(row => row[1] === 'DEFAULT').map(row => String(row[0] ?? ''))
      const rest = supported.filter(row => row[1] !== 'DEFAULT').map(row => String(row[0] ?? '')).sort()
      return [...defaults, ...rest]
    },
    parseTableOptions(row) {
      const [engine, collation, rowFormat, autoIncrement, comment] = row ?? []
      return { engine: String(engine ?? 'InnoDB'), collation: String(collation ?? ''), rowFormat: String(rowFormat ?? 'DEFAULT').toUpperCase(), autoIncrement: autoIncrement == null ? '' : String(autoIncrement), comment: String(comment ?? '') }
    },
  }
}

export type CreateTableWizardRoute =
  | 'mysql' | 'postgres' | 'sqlite' | 'duckdb' | 'sqlServer' | 'oracle' | 'clickHouse' | 'legacySqlFallback'

function createStrategy(connType: ConnType, route: CreateTableWizardRoute): CreateTableWizardStrategy {
  return {
    connType,
    route,
    metadata: route === 'mysql' ? createMysqlMetadataStrategy() : null,
    buildCreateSql(input) { return buildCreateSql(connType, input) },
    buildCreateStatements(input) {
      const base = buildCreateSql(connType, { ...input, triggers: [] })
      const statements = !base.startsWith('--')
        ? [{ sql: base }, ...(isMysqlFamily(connType) ? buildMysqlTriggerEdits(input.schema, input.table, input.triggers, []) : [])]
        : []
      return { sql: statements.length ? statements.map(statement => statement.sql).join('\n\n') : base, statements }
    },
    buildAlterSql(input) { return buildAlterSql(connType, input) },
    buildStructureEditStatements(input) {
      const base = buildAlterSql(connType, input)
      if (base.startsWith('--') && base !== '-- 结构未发生变化') throw new Error(base.slice(3))
      const foreignKeys = buildForeignKeyAlterStatements(connType, input.schema, input.table, input.fkeys, input.origFkeys, input.ssSchema)
      const triggers = isMysqlFamily(connType) ? buildMysqlTriggerEdits(input.schema, input.table, input.triggers, input.origTriggers) : []
      const drops = foreignKeys.filter(sql => /\bDROP (?:FOREIGN KEY|CONSTRAINT)\b/.test(sql))
      const additions = foreignKeys.filter(sql => !drops.includes(sql))
      return [...drops.map(sql => ({ sql })), ...(base.startsWith('--') ? [] : [{ sql: base }]), ...additions.map(sql => ({ sql })), ...triggers]
    },
  }
}

export function selectCreateTableWizardStrategy(connType: ConnType): CreateTableWizardStrategy {
  switch (connType) {
    case 'mysql': return createStrategy(connType, 'mysql')
    case 'mariadb': return createStrategy(connType, 'mysql')
    case 'tidb': return createStrategy(connType, 'mysql')
    case 'oceanBase': return createStrategy(connType, 'mysql')
    case 'postgres': return createStrategy(connType, 'postgres')
    case 'kingBase': return createStrategy(connType, 'postgres')
    case 'openGauss': return createStrategy(connType, 'postgres')
    case 'sqlite': return createStrategy(connType, 'sqlite')
    case 'duckdb': return createStrategy(connType, 'duckdb')
    case 'sqlServer': return createStrategy(connType, 'sqlServer')
    case 'oracle': return createStrategy(connType, 'oracle')
    case 'clickHouse': return createStrategy(connType, 'clickHouse')
    case 'redis': return createStrategy(connType, 'legacySqlFallback')
    case 'mongodb': return createStrategy(connType, 'legacySqlFallback')
    case 'local': return createStrategy(connType, 'legacySqlFallback')
    case 'ssh': return createStrategy(connType, 'legacySqlFallback')
    default: {
      const unreachable: never = connType
      return unreachable
    }
  }
}
