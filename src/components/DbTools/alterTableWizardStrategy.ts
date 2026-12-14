import type { ConnType } from '../../types'
import { isMysqlFamily, qid, sqlServerRename, tableRef } from '../../utils/sqlDialect.ts'
import { mysqlExistingColumnAlter } from './alterTableSafety.ts'

export interface AlterWizardColumn {
  name: string
  dataType: string
  nullable: boolean
  defaultValue: string
  comment: string
  key: string
  _id: string
  _deleted: boolean
  _isNew: boolean
  _original?: { name: string; dataType: string; nullable: boolean; defaultValue: string; comment: string }
  _invisible?: boolean
  _invisibleOrig?: boolean
  _isPersistent?: boolean
  _isVirtual?: boolean
}

type StrategyType = ConnType | undefined

export interface MariaPeriod { name: string; start: string; end: string }
export interface AlterTableWizardStrategy {
  readonly connType: StrategyType
  readonly mariaPeriodMetadata: null | {
    buildQuery(schema: string, table: string): string
    parse(rows: (string | null)[][]): MariaPeriod[]
  }
}

const mariaPeriodMetadata = {
  buildQuery(schema: string, table: string): string {
    return `SHOW CREATE TABLE ${tableRef('mariadb', schema, table)}`
  },
  parse(rows: (string | null)[][]): MariaPeriod[] {
    const ddl = rows[0]?.[1] ?? ''
    const periodRe = /PERIOD\s+FOR\s+`?(\w+)`?\s*\(`?(\w+)`?,\s*`?(\w+)`?\)/gi
    const found: MariaPeriod[] = []
    let match: RegExpExecArray | null
    while ((match = periodRe.exec(ddl)) !== null) found.push({ name: match[1], start: match[2], end: match[3] })
    return found
  },
}

export function selectAlterTableWizardStrategy(connType: StrategyType): AlterTableWizardStrategy {
  return { connType, mariaPeriodMetadata: connType === 'mariadb' ? mariaPeriodMetadata : null }
}

function buildSqlServerAlter(schema: string, table: string, cols: AlterWizardColumn[], connType: ConnType): string {
  const tref = tableRef(connType, schema, table)
  const q = (s: string) => qid(connType, s)
  const lit = (v: string) => `'${v.replace(/'/g, "''")}'`
  const stmts: string[] = []
  for (const col of cols) {
    if (col._isNew && !col._deleted) {
      let s = `ALTER TABLE ${tref} ADD ${q(col.name)} ${col.dataType || 'NVARCHAR(255)'}`
      if (col.defaultValue) s += ` DEFAULT ${lit(col.defaultValue)}`
      s += col.nullable ? '' : ' NOT NULL'
      stmts.push(s + ';')
    } else if (col._deleted && !col._isNew) {
      stmts.push(`ALTER TABLE ${tref} DROP COLUMN ${q(col._original?.name ?? col.name)};`)
    } else if (!col._isNew && !col._deleted && col._original) {
      const orig = col._original
      const type = col.dataType || orig.dataType
      if (col.dataType !== orig.dataType || col.nullable !== orig.nullable)
        stmts.push(`ALTER TABLE ${tref} ALTER COLUMN ${q(orig.name)} ${type}${col.nullable ? ' NULL' : ' NOT NULL'};`)
      if (col.defaultValue !== orig.defaultValue && col.defaultValue)
        stmts.push(`ALTER TABLE ${tref} ADD DEFAULT ${lit(col.defaultValue)} FOR ${q(orig.name)};`)
      if (col.name !== orig.name) stmts.push(sqlServerRename(schema, table, col.name, orig.name))
    }
  }
  return stmts.length === 0 ? '-- 无变更' : stmts.join('\n')
}

function buildOracleAlter(schema: string, table: string, cols: AlterWizardColumn[], connType: ConnType): string {
  const tref = tableRef(connType, schema, table)
  const q = (s: string) => qid(connType, s)
  const lit = (v: string) => `'${v.replace(/'/g, "''")}'`
  const stmts: string[] = []
  for (const col of cols) {
    if (col._isNew && !col._deleted) {
      let inner = `${q(col.name)} ${col.dataType || 'VARCHAR2(255)'}`
      if (col.defaultValue) inner += ` DEFAULT ${lit(col.defaultValue)}`
      if (!col.nullable) inner += ' NOT NULL'
      stmts.push(`ALTER TABLE ${tref} ADD (${inner});`)
    } else if (col._deleted && !col._isNew) {
      stmts.push(`ALTER TABLE ${tref} DROP COLUMN ${q(col._original?.name ?? col.name)};`)
    } else if (!col._isNew && !col._deleted && col._original) {
      const orig = col._original
      const mod: string[] = []
      if (col.dataType !== orig.dataType) mod.push(col.dataType)
      if (col.nullable !== orig.nullable) mod.push(col.nullable ? 'NULL' : 'NOT NULL')
      if (col.defaultValue !== orig.defaultValue) mod.push(col.defaultValue ? `DEFAULT ${lit(col.defaultValue)}` : 'DEFAULT NULL')
      if (mod.length) stmts.push(`ALTER TABLE ${tref} MODIFY (${q(orig.name)} ${mod.join(' ')});`)
      if (col.comment !== orig.comment && col.comment) stmts.push(`COMMENT ON COLUMN ${tref}.${q(orig.name)} IS ${lit(col.comment)};`)
      if (col.name !== orig.name) stmts.push(`ALTER TABLE ${tref} RENAME COLUMN ${q(orig.name)} TO ${q(col.name)};`)
    }
  }
  return stmts.length === 0 ? '-- 无变更' : stmts.join('\n')
}

function buildPostgresAlter(schema: string, table: string, cols: AlterWizardColumn[], connType: ConnType): string {
  const tref = tableRef(connType, schema, table)
  const q = (s: string) => qid(connType, s)
  const stmts: string[] = []
  for (const col of cols) {
    if (col._isNew && !col._deleted) {
      const def = `${q(col.name)} ${col.dataType || 'VARCHAR(255)'}` + (col.nullable ? '' : ' NOT NULL') +
        (col.defaultValue ? ` DEFAULT '${col.defaultValue.replace(/'/g, "''")}'` : '')
      stmts.push(`ALTER TABLE ${tref} ADD COLUMN ${def};`)
    } else if (col._deleted && !col._isNew) {
      stmts.push(`ALTER TABLE ${tref} DROP COLUMN ${q(col._original?.name ?? col.name)};`)
    } else if (!col._isNew && !col._deleted && col._original) {
      const orig = col._original
      if (col.dataType !== orig.dataType) stmts.push(`ALTER TABLE ${tref} ALTER COLUMN ${q(orig.name)} TYPE ${col.dataType};`)
      if (col.nullable !== orig.nullable) stmts.push(`ALTER TABLE ${tref} ALTER COLUMN ${q(orig.name)} ${col.nullable ? 'DROP' : 'SET'} NOT NULL;`)
      if (col.defaultValue !== orig.defaultValue) {
        if (col.defaultValue) stmts.push(`ALTER TABLE ${tref} ALTER COLUMN ${q(orig.name)} SET DEFAULT '${col.defaultValue.replace(/'/g, "''")}';`)
        else stmts.push(`ALTER TABLE ${tref} ALTER COLUMN ${q(orig.name)} DROP DEFAULT;`)
      }
      if (col.name !== orig.name) stmts.push(`ALTER TABLE ${tref} RENAME COLUMN ${q(orig.name)} TO ${q(col.name)};`)
      if (col.comment !== orig.comment && col.comment) stmts.push(`COMMENT ON COLUMN ${tref}.${q(col.name)} IS '${col.comment.replace(/'/g, "''")}';`)
    }
  }
  return stmts.length === 0 ? '-- 无变更' : stmts.join('\n')
}

function buildMysqlAlter(schema: string, table: string, cols: AlterWizardColumn[], connType: ConnType, isMaria: boolean): string {
  const tref = tableRef(connType, schema, table)
  const q = (s: string) => qid(connType, s)
  const parts: string[] = []
  for (const col of cols) {
    const invSuffix = isMaria && col._invisible ? ' INVISIBLE' : ''
    if (col._isNew && !col._deleted) {
      const colDef = `${q(col.name)} ${col.dataType || 'VARCHAR(255)'}` + (col.nullable ? '' : ' NOT NULL') +
        (col.defaultValue ? ` DEFAULT '${col.defaultValue.replace(/'/g, "''")}'` : '') +
        (isMysqlFamily(connType) && col.comment ? ` COMMENT '${col.comment.replace(/'/g, "''")}'` : '') + invSuffix
      parts.push(`  ADD COLUMN ${colDef}`)
    } else if (col._deleted && !col._isNew) {
      parts.push(`  DROP COLUMN ${q(col._original?.name ?? col.name)}`)
    } else if (!col._isNew && !col._deleted) {
      const orig = col._original
      if (!orig) continue
      const invisibleChanged = isMaria && col._invisible !== col._invisibleOrig
      const change = mysqlExistingColumnAlter(connType, orig, col, invisibleChanged)
      if (change.error) return `-- ${change.error}`
      if (change.sql) parts.push(`  ${change.sql}`)
    }
  }
  if (parts.length === 0) return '-- 无变更'
  return `ALTER TABLE ${tref}\n${parts.join(',\n')};`
}

export function buildAlterWizardSql(schema: string, table: string, cols: AlterWizardColumn[], connType: StrategyType, isMaria = false): string {
  switch (connType) {
    case 'sqlServer': return buildSqlServerAlter(schema, table, cols, connType)
    case 'oracle': return buildOracleAlter(schema, table, cols, connType)
    case 'postgres': case 'kingBase': case 'openGauss': return buildPostgresAlter(schema, table, cols, connType)
    case 'mysql': case 'mariadb': case 'tidb': case 'oceanBase':
      return buildMysqlAlter(schema, table, cols, connType, isMaria)
    case 'sqlite': case 'duckdb': case 'clickHouse': case 'redis': case 'mongodb': case 'local': case 'ssh':
      return buildMysqlAlter(schema, table, cols, connType, isMaria)
    case undefined: return buildMysqlAlter(schema, table, cols, 'mysql', isMaria)
    default: {
      const unreachable: never = connType
      return unreachable
    }
  }
}

export function buildDuckAlterStatements(schema: string, table: string, cols: AlterWizardColumn[]): string[] {
  const q = (s: string) => '"' + s.replace(/"/g, '""') + '"'
  const tref = schema ? `${q(schema)}.${q(table)}` : q(table)
  const stmts: string[] = []
  for (const col of cols) {
    if (col._isNew && !col._deleted) {
      const nullStr = col.nullable ? '' : ' NOT NULL'
      const defStr = col.defaultValue ? ` DEFAULT '${col.defaultValue.replace(/'/g, "''")}'` : ''
      stmts.push(`ALTER TABLE ${tref} ADD COLUMN ${q(col.name)} ${col.dataType || 'VARCHAR'}${nullStr}${defStr};`)
    } else if (col._deleted && !col._isNew) {
      stmts.push(`ALTER TABLE ${tref} DROP COLUMN ${q(col._original?.name ?? col.name)};`)
    } else if (!col._isNew && !col._deleted && col._original) {
      const orig = col._original
      if (col.name !== orig.name) stmts.push(`ALTER TABLE ${tref} RENAME COLUMN ${q(orig.name)} TO ${q(col.name)};`)
      if (col.dataType !== orig.dataType) stmts.push(`ALTER TABLE ${tref} ALTER COLUMN ${q(col.name)} TYPE ${col.dataType};`)
      if (col.nullable !== orig.nullable) stmts.push(col.nullable
        ? `ALTER TABLE ${tref} ALTER COLUMN ${q(col.name)} DROP NOT NULL;`
        : `ALTER TABLE ${tref} ALTER COLUMN ${q(col.name)} SET NOT NULL;`)
      if (col.defaultValue !== orig.defaultValue) stmts.push(col.defaultValue
        ? `ALTER TABLE ${tref} ALTER COLUMN ${q(col.name)} SET DEFAULT '${col.defaultValue.replace(/'/g, "''")}';`
        : `ALTER TABLE ${tref} ALTER COLUMN ${q(col.name)} DROP DEFAULT;`)
    }
  }
  return stmts
}
