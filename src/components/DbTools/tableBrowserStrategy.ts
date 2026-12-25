import type { ConnType } from '../../types'
import { normalizeMysqlDdlForDisplay } from '../../utils/mysqlDdlDisplay.ts'
import { buildIndexSql, isMysqlFamily, qid, tableRef as dialectTableRef } from '../../utils/sqlDialect.ts'

export interface TableBrowserColumnMeta {
  type: string
  key: string
  comment: string
  nullable: string
  def: string | null
  extra: string
}

export interface TableBrowserMetaResult {
  columns?: string[]
  rows: (string | null)[][]
}

export interface TableBrowserContext {
  connType: ConnType | string
  schema: string
  table: string
  ssSchema?: string
}

export interface TableBrowserPageArgs {
  tableRef: string
  where: string
  order: string
  offset: number
  pageSize: number
}

export interface TableBrowserStrategy {
  maintenanceSupported: boolean
  optimizeSupported: boolean
  buildLikeValue(value: string): string
  buildPageSql(args: TableBrowserPageArgs): string
  buildPreviewSql(args: TableBrowserPageArgs): string
  buildOpenQuerySql(tableRef: string): string
  buildColumnMetaSql(context: TableBrowserContext): string | null
  mapColumnMeta(result: TableBrowserMetaResult): Record<string, TableBrowserColumnMeta>
  buildDetailColumnsSql(context: TableBrowserContext): string | null
  buildDetailIndexesSql(context: TableBrowserContext): string | null
  normalizeDdl(ddl: string): string
  buildMaintenanceSql(kind: 'OPTIMIZE' | 'ANALYZE' | 'CHECK', tableRef: string): string | null
  buildClearTableSql(tableRef: string): string
}

function escapeSqlString(value: string): string {
  return value.replace(/'/g, "''")
}

function quoteTable(context: TableBrowserContext): string {
  return dialectTableRef(context.connType, context.schema, context.table, context.ssSchema)
}

function buildLikeValue(value: string, mysql: boolean): string {
  const escaped = value.replace(/'/g, "''")
  return mysql
    ? `'%${escaped.replace(/%/g, '\\%').replace(/_/g, '\\_')}%'`
    : `'%${escaped.replace(/%/g, '!%').replace(/_/g, '!_')}%' ESCAPE '!'`
}

function buildPageSql(args: TableBrowserPageArgs, connType: ConnType | string): string {
  const { tableRef, where, order, offset, pageSize } = args
  if (connType === 'oracle') {
    return `SELECT * FROM ${tableRef} ${where} ${order} OFFSET ${offset} ROWS FETCH NEXT ${pageSize} ROWS ONLY`
  }
  if (connType === 'sqlServer') {
    return `SELECT * FROM ${tableRef} ${where} ${order || 'ORDER BY (SELECT NULL)'} OFFSET ${offset} ROWS FETCH NEXT ${pageSize} ROWS ONLY`
  }
  return `SELECT * FROM ${tableRef} ${where} ${order} LIMIT ${pageSize} OFFSET ${offset}`
}

function buildPreviewSql(args: TableBrowserPageArgs, connType: ConnType | string): string {
  const { tableRef, where, order, pageSize } = args
  if (connType === 'oracle') return `SELECT * FROM ${tableRef} ${where} ${order} FETCH FIRST ${pageSize} ROWS ONLY`
  if (connType === 'sqlServer') return `SELECT TOP ${pageSize} * FROM ${tableRef} ${where} ${order}`
  return `SELECT * FROM ${tableRef} ${where} ${order} LIMIT ${pageSize}`
}

function buildOpenQuerySql(tableRef: string, connType: ConnType | string): string {
  if (connType === 'oracle') return `SELECT * FROM ${tableRef} FETCH FIRST 100 ROWS ONLY;`
  if (connType === 'sqlServer') return `SELECT TOP 100 * FROM ${tableRef};`
  return `SELECT * FROM ${tableRef} LIMIT 100;`
}

function mapRows(
  result: TableBrowserMetaResult,
  map: (row: (string | null)[]) => [string, TableBrowserColumnMeta],
): Record<string, TableBrowserColumnMeta> {
  const output: Record<string, TableBrowserColumnMeta> = {}
  result.rows.forEach(row => {
    const [name, meta] = map(row)
    output[name] = meta
  })
  return output
}

function mapMysqlMeta(result: TableBrowserMetaResult): Record<string, TableBrowserColumnMeta> {
  return mapRows(result, r => [String(r[0] ?? ''), {
    type: String(r[1] ?? ''), key: String(r[2] ?? ''), comment: String(r[3] ?? ''),
    nullable: String(r[4] ?? ''), def: r[5], extra: String(r[6] ?? ''),
  }])
}

function mapOracleMeta(result: TableBrowserMetaResult): Record<string, TableBrowserColumnMeta> {
  return mapRows(result, r => [String(r[0] ?? ''), {
    type: String(r[1] ?? ''), key: String(r[2] ?? ''), comment: String(r[3] ?? ''),
    nullable: String(r[4] ?? ''), def: r[5] ?? null, extra: '',
  }])
}

function mapPostgresMeta(result: TableBrowserMetaResult): Record<string, TableBrowserColumnMeta> {
  return mapRows(result, r => [String(r[0] ?? ''), {
    type: String(r[1] ?? ''), key: String(r[2] ?? ''), comment: String(r[3] ?? ''),
    nullable: String(r[4] ?? ''), def: r[5] ?? null,
    extra: `${r[6] === 'ALWAYS' ? 'GENERATED' : ''} ${r[7] === 'YES' ? 'IDENTITY' : ''}`,
  }])
}

function mapDuckdbMeta(result: TableBrowserMetaResult): Record<string, TableBrowserColumnMeta> {
  return mapRows(result, r => [String(r[0] ?? ''), {
    type: String(r[1] ?? ''), key: String(r[2] ?? ''), comment: '',
    nullable: String(r[4] ?? ''), def: r[5] ?? null, extra: '',
  }])
}

function mapClickHouseMeta(result: TableBrowserMetaResult): Record<string, TableBrowserColumnMeta> {
  return mapRows(result, r => [String(r[0] ?? ''), {
    type: String(r[1] ?? ''), key: String(r[2] ?? ''), comment: '',
    nullable: String(r[4] ?? ''), def: r[5] ?? null, extra: '',
  }])
}

function mapSqlServerMeta(result: TableBrowserMetaResult): Record<string, TableBrowserColumnMeta> {
  return mapRows(result, r => [String(r[0] ?? ''), {
    type: String(r[1] ?? ''), key: String(r[2] ?? ''), comment: String(r[3] ?? ''),
    nullable: String(r[4] ?? ''), def: r[5] ?? null, extra: '',
  }])
}

function mapSqliteMeta(result: TableBrowserMetaResult): Record<string, TableBrowserColumnMeta> {
  const columns = result.columns ?? []
  const index = (name: string) => columns.indexOf(name)
  const nameI = index('name')
  const typeI = index('type')
  const nullableI = index('notnull')
  const defaultI = index('dflt_value')
  const primaryKeyI = index('pk')
  const hiddenI = index('hidden')
  return mapRows(result, row => {
    const pkValue = primaryKeyI >= 0 ? row[primaryKeyI] : null
    const isPrimaryKey = pkValue !== null && pkValue !== '0'
    return [String(nameI >= 0 ? row[nameI] : '') ?? '', {
      type: String(typeI >= 0 ? row[typeI] : ''),
      key: isPrimaryKey ? 'PRI' : '',
      comment: '',
      nullable: nullableI >= 0 && row[nullableI] === '1' ? 'NO' : 'YES',
      def: defaultI >= 0 ? row[defaultI] : null,
      extra: hiddenI >= 0 && row[hiddenI] !== '0' ? 'GENERATED' : '',
    }]
  })
}

function buildMysqlColumnMetaSql(context: TableBrowserContext): string {
  const schema = escapeSqlString(context.schema)
  const table = escapeSqlString(context.table)
  return `SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), CAST(COLUMN_KEY AS CHAR), CAST(COLUMN_COMMENT AS CHAR), `
    + `CAST(IS_NULLABLE AS CHAR), CAST(COLUMN_DEFAULT AS CHAR), CAST(EXTRA AS CHAR) `
    + `FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='${schema}' AND TABLE_NAME='${table}' ORDER BY ORDINAL_POSITION`
}

function buildOracleColumnMetaSql(context: TableBrowserContext): string {
  const schema = escapeSqlString(context.schema)
  const table = escapeSqlString(context.table)
  return `SELECT c.COLUMN_NAME, c.DATA_TYPE, `
    + `CASE WHEN pk.COLUMN_NAME IS NOT NULL THEN 'PRI' ELSE '' END, `
    + `tc.COMMENTS, c.NULLABLE, c.DATA_DEFAULT `
    + `FROM ALL_TAB_COLUMNS c `
    + `LEFT JOIN ALL_COL_COMMENTS tc ON tc.OWNER=c.OWNER AND tc.TABLE_NAME=c.TABLE_NAME AND tc.COLUMN_NAME=c.COLUMN_NAME `
    + `LEFT JOIN (`
    +   `SELECT cc.COLUMN_NAME FROM ALL_CONSTRAINTS con `
    +   `JOIN ALL_CONS_COLUMNS cc ON cc.CONSTRAINT_NAME=con.CONSTRAINT_NAME AND cc.OWNER=con.OWNER `
    +   `WHERE con.CONSTRAINT_TYPE='P' AND con.OWNER='${schema}' AND con.TABLE_NAME='${table}'`
    + `) pk ON pk.COLUMN_NAME=c.COLUMN_NAME `
    + `WHERE c.OWNER='${schema}' AND c.TABLE_NAME='${table}' ORDER BY c.COLUMN_ID`
}

function buildPostgresColumnMetaSql(context: TableBrowserContext): string {
  const schema = escapeSqlString(context.schema || 'public')
  const table = escapeSqlString(context.table)
  return `SELECT c.column_name, c.data_type, `
    + `CASE WHEN kcu.column_name IS NOT NULL THEN 'PRI' ELSE '' END, `
    + `pgd.description, c.is_nullable, c.column_default, c.is_generated, c.is_identity `
    + `FROM information_schema.columns c `
    + `LEFT JOIN information_schema.table_constraints tc `
    +   `ON tc.table_schema=c.table_schema AND tc.table_name=c.table_name AND tc.constraint_type='PRIMARY KEY' `
    + `LEFT JOIN information_schema.key_column_usage kcu `
    +   `ON kcu.constraint_name=tc.constraint_name AND kcu.column_name=c.column_name AND kcu.table_schema=c.table_schema `
    + `LEFT JOIN pg_catalog.pg_statio_all_tables st `
    +   `ON st.schemaname=c.table_schema AND st.relname=c.table_name `
    + `LEFT JOIN pg_catalog.pg_description pgd `
    +   `ON pgd.objoid=st.relid AND pgd.objsubid=c.ordinal_position `
    + `WHERE c.table_schema='${schema}' AND c.table_name='${table}' ORDER BY c.ordinal_position`
}

function splitDuckdbSchema(schema: string): [string, string] {
  return schema.includes('\x1f') ? schema.split('\x1f', 2) as [string, string] : ['', schema || 'main']
}

function buildDuckdbColumnMetaSql(context: TableBrowserContext): string {
  const [catalogName, schemaName] = splitDuckdbSchema(context.schema)
  const catalogFilter = catalogName ? ` AND c.table_catalog='${escapeSqlString(catalogName)}'` : ''
  return `SELECT c.column_name, c.data_type, `
    + `CASE WHEN kcu.column_name IS NOT NULL THEN 'PRI' ELSE '' END, `
    + `'', c.is_nullable, c.column_default `
    + `FROM information_schema.columns c `
    + `LEFT JOIN information_schema.table_constraints tc `
    +   `ON tc.table_catalog=c.table_catalog AND tc.table_schema=c.table_schema AND tc.table_name=c.table_name AND tc.constraint_type='PRIMARY KEY' `
    + `LEFT JOIN information_schema.key_column_usage kcu `
    +   `ON kcu.constraint_catalog=tc.constraint_catalog AND kcu.constraint_schema=tc.constraint_schema AND kcu.constraint_name=tc.constraint_name AND kcu.column_name=c.column_name AND kcu.table_catalog=c.table_catalog AND kcu.table_schema=c.table_schema `
    + `WHERE c.table_schema='${escapeSqlString(schemaName)}'${catalogFilter} AND c.table_name='${escapeSqlString(context.table)}' ORDER BY c.ordinal_position`
}

function buildClickHouseColumnMetaSql(context: TableBrowserContext): string {
  return `SELECT name, type, if(is_in_primary_key, 'PRI', ''), '', if(startsWith(type,'Nullable'),'YES','NO'), default_expression `
    + `FROM system.columns WHERE database='${escapeSqlString(context.schema)}' AND table='${escapeSqlString(context.table)}' ORDER BY position`
}

function buildSqlServerColumnMetaSql(context: TableBrowserContext): string {
  const schemaName = context.ssSchema || 'dbo'
  const db = context.schema ? `${qid(context.connType, context.schema)}.` : ''
  const tableRef = dialectTableRef(context.connType, context.schema, context.table, context.ssSchema)
  return `SELECT c.COLUMN_NAME, c.DATA_TYPE, `
    + `CASE WHEN kcu.COLUMN_NAME IS NOT NULL THEN 'PRI' ELSE '' END, `
    + `CAST(ep.value AS NVARCHAR(MAX)), c.IS_NULLABLE, c.COLUMN_DEFAULT `
    + `FROM ${db}INFORMATION_SCHEMA.COLUMNS c `
    + `LEFT JOIN ${db}INFORMATION_SCHEMA.TABLE_CONSTRAINTS tc `
    +   `ON tc.TABLE_SCHEMA=c.TABLE_SCHEMA AND tc.TABLE_NAME=c.TABLE_NAME AND tc.CONSTRAINT_TYPE='PRIMARY KEY' `
    + `LEFT JOIN ${db}INFORMATION_SCHEMA.KEY_COLUMN_USAGE kcu `
    +   `ON kcu.CONSTRAINT_CATALOG=tc.CONSTRAINT_CATALOG AND kcu.CONSTRAINT_SCHEMA=tc.CONSTRAINT_SCHEMA AND kcu.CONSTRAINT_NAME=tc.CONSTRAINT_NAME AND kcu.TABLE_CATALOG=c.TABLE_CATALOG AND kcu.TABLE_SCHEMA=c.TABLE_SCHEMA AND kcu.TABLE_NAME=c.TABLE_NAME AND kcu.COLUMN_NAME=c.COLUMN_NAME `
    + `LEFT JOIN ${db}sys.extended_properties ep `
    +   `ON ep.major_id=OBJECT_ID(N'${escapeSqlString(tableRef)}') AND ep.minor_id=c.ORDINAL_POSITION AND ep.name='MS_Description' `
    + `WHERE c.TABLE_SCHEMA=N'${escapeSqlString(schemaName)}' AND c.TABLE_NAME=N'${escapeSqlString(context.table)}' ORDER BY c.ORDINAL_POSITION`
}

function buildSqliteColumnMetaSql(context: TableBrowserContext): string {
  return `PRAGMA table_xinfo("${context.table.replace(/"/g, '""')}")`
}

function buildMysqlDetailColumnsSql(context: TableBrowserContext): string {
  return `SHOW FULL COLUMNS FROM ${quoteTable(context)}`
}

function buildPostgresDetailColumnsSql(context: TableBrowserContext): string {
  const schema = escapeSqlString(context.schema || 'public')
  const table = escapeSqlString(context.table)
  return `SELECT c.column_name, c.data_type, c.character_maximum_length, c.is_nullable, c.column_default, pgd.description `
    + `FROM information_schema.columns c `
    + `LEFT JOIN pg_catalog.pg_statio_all_tables st ON st.schemaname=c.table_schema AND st.relname=c.table_name `
    + `LEFT JOIN pg_catalog.pg_description pgd ON pgd.objoid=st.relid AND pgd.objsubid=c.ordinal_position `
    + `WHERE c.table_schema='${schema}' AND c.table_name='${table}' ORDER BY c.ordinal_position`
}

function buildOracleDetailColumnsSql(context: TableBrowserContext): string {
  const schema = escapeSqlString(context.schema.toUpperCase())
  const table = escapeSqlString(context.table.toUpperCase())
  return `SELECT COLUMN_NAME, DATA_TYPE, DATA_LENGTH, NULLABLE, DATA_DEFAULT, COLUMN_ID `
    + `FROM ALL_TAB_COLUMNS `
    + `WHERE OWNER='${schema}' AND TABLE_NAME='${table}' ORDER BY COLUMN_ID`
}

function buildDuckdbDetailColumnsSql(context: TableBrowserContext): string {
  const schemaOrDefault = context.schema || 'main'
  const [catalogName, schemaName] = splitDuckdbSchema(schemaOrDefault)
  const catalogFilter = catalogName ? ` AND table_catalog='${escapeSqlString(catalogName)}'` : ''
  return `SELECT column_name, data_type, character_maximum_length, is_nullable, column_default, ordinal_position `
    + `FROM information_schema.columns `
    + `WHERE table_schema='${escapeSqlString(schemaName)}'${catalogFilter} AND table_name='${escapeSqlString(context.table)}' ORDER BY ordinal_position`
}

function buildClickHouseDetailColumnsSql(context: TableBrowserContext): string {
  return `SELECT name, type, position, if(is_in_primary_key,'YES','NO') AS pk, default_kind, default_expression, comment `
    + `FROM system.columns WHERE database='${escapeSqlString(context.schema)}' AND table='${escapeSqlString(context.table)}' ORDER BY position`
}

function buildSqlServerDetailColumnsSql(context: TableBrowserContext): string {
  const schemaName = context.ssSchema || 'dbo'
  const db = context.schema ? `${qid(context.connType, context.schema)}.` : ''
  return `SELECT c.COLUMN_NAME, c.DATA_TYPE, c.CHARACTER_MAXIMUM_LENGTH, c.IS_NULLABLE, c.COLUMN_DEFAULT `
    + `FROM ${db}INFORMATION_SCHEMA.COLUMNS c `
    + `WHERE c.TABLE_SCHEMA=N'${escapeSqlString(schemaName)}' AND c.TABLE_NAME=N'${escapeSqlString(context.table)}' ORDER BY c.ORDINAL_POSITION`
}

const BASE: Omit<TableBrowserStrategy, 'buildColumnMetaSql' | 'mapColumnMeta' | 'buildDetailColumnsSql' | 'buildDetailIndexesSql' | 'normalizeDdl'> = {
  maintenanceSupported: false,
  optimizeSupported: false,
  buildLikeValue(value) { return buildLikeValue(value, false) },
  buildPageSql(args) { return buildPageSql(args, 'other') },
  buildPreviewSql(args) { return buildPreviewSql(args, 'other') },
  buildOpenQuerySql(tableRef) { return buildOpenQuerySql(tableRef, 'other') },
  buildMaintenanceSql() { return null },
  buildClearTableSql(tableRef) { return `TRUNCATE TABLE ${tableRef};` },
}

function makeStrategy(
  connType: ConnType | string,
  buildColumnMetaSql: (context: TableBrowserContext) => string | null,
  mapColumnMeta: (result: TableBrowserMetaResult) => Record<string, TableBrowserColumnMeta>,
  buildDetailColumnsSql: (context: TableBrowserContext) => string | null,
  options: { maintenanceSupported?: boolean; optimizeSupported?: boolean } = {},
): TableBrowserStrategy {
  const maintenanceSupported = options.maintenanceSupported ?? false
  const optimizeSupported = options.optimizeSupported ?? false
  return {
    ...BASE,
    maintenanceSupported,
    optimizeSupported,
    buildLikeValue(value) { return buildLikeValue(value, isMysqlFamily(connType)) },
    buildPageSql(args) { return buildPageSql(args, connType) },
    buildPreviewSql(args) { return buildPreviewSql(args, connType) },
    buildOpenQuerySql(tableRef) { return buildOpenQuerySql(tableRef, connType) },
    buildColumnMetaSql,
    mapColumnMeta,
    buildDetailColumnsSql,
    buildDetailIndexesSql(context) { return buildIndexSql(connType, context.schema, context.table, context.ssSchema) },
    normalizeDdl(ddl) { return isMysqlFamily(connType) ? normalizeMysqlDdlForDisplay(ddl) : ddl },
    buildMaintenanceSql(kind, tableRef) {
      if (!maintenanceSupported || kind === 'OPTIMIZE' && !optimizeSupported) return null
      if (kind === 'CHECK' && connType === 'tidb') return `ADMIN CHECK TABLE ${tableRef};`
      return `${kind} TABLE ${tableRef};`
    },
    buildClearTableSql(tableRef) {
      return connType === 'sqlite' ? `DELETE FROM ${tableRef};` : `TRUNCATE TABLE ${tableRef};`
    },
  }
}

const UNSUPPORTED = makeStrategy('other', () => null, () => ({}), () => null)

const MYSQL = makeStrategy('mysql', buildMysqlColumnMetaSql, mapMysqlMeta, buildMysqlDetailColumnsSql, {
  maintenanceSupported: true, optimizeSupported: true,
})
const MARIADB = makeStrategy('mariadb', buildMysqlColumnMetaSql, mapMysqlMeta, buildMysqlDetailColumnsSql, {
  maintenanceSupported: true, optimizeSupported: true,
})
const TIDB = makeStrategy('tidb', buildMysqlColumnMetaSql, mapMysqlMeta, buildMysqlDetailColumnsSql, {
  maintenanceSupported: true, optimizeSupported: false,
})
const OCEAN_BASE = makeStrategy('oceanBase', buildMysqlColumnMetaSql, mapMysqlMeta, buildMysqlDetailColumnsSql, {
  maintenanceSupported: true, optimizeSupported: true,
})
const POSTGRES = makeStrategy('postgres', buildPostgresColumnMetaSql, mapPostgresMeta, buildPostgresDetailColumnsSql)
const KING_BASE = makeStrategy('kingBase', buildPostgresColumnMetaSql, mapPostgresMeta, buildPostgresDetailColumnsSql)
const OPEN_GAUSS = makeStrategy('openGauss', buildPostgresColumnMetaSql, mapPostgresMeta, buildPostgresDetailColumnsSql)
const SQLITE = makeStrategy('sqlite', buildSqliteColumnMetaSql, mapSqliteMeta, context => `PRAGMA table_info("${context.table.replace(/"/g, '""')}")`)
const DUCKDB = makeStrategy('duckdb', buildDuckdbColumnMetaSql, mapDuckdbMeta, buildDuckdbDetailColumnsSql)
const CLICKHOUSE = makeStrategy('clickHouse', buildClickHouseColumnMetaSql, mapClickHouseMeta, buildClickHouseDetailColumnsSql)
const SQL_SERVER = makeStrategy('sqlServer', buildSqlServerColumnMetaSql, mapSqlServerMeta, buildSqlServerDetailColumnsSql)
const ORACLE = makeStrategy('oracle', buildOracleColumnMetaSql, mapOracleMeta, buildOracleDetailColumnsSql)

const STRATEGIES: Partial<Record<ConnType, TableBrowserStrategy>> = {
  local: UNSUPPORTED,
  ssh: UNSUPPORTED,
  mysql: MYSQL,
  postgres: POSTGRES,
  sqlite: SQLITE,
  redis: UNSUPPORTED,
  tidb: TIDB,
  oceanBase: OCEAN_BASE,
  mariadb: MARIADB,
  kingBase: KING_BASE,
  openGauss: OPEN_GAUSS,
  clickHouse: CLICKHOUSE,
  mongodb: UNSUPPORTED,
  duckdb: DUCKDB,
  sqlServer: SQL_SERVER,
  oracle: ORACLE,
}

export function selectTableBrowserStrategy(connType?: ConnType | string): TableBrowserStrategy {
  if (connType?.toLowerCase() === 'oracle') return ORACLE
  return (connType ? STRATEGIES[connType as ConnType] : undefined) ?? UNSUPPORTED
}

export type TemporalKind = 'date' | 'time' | 'datetime'

export function temporalKind(connType: string, type = ''): TemporalKind | undefined {
  const name = type.trim().toLowerCase().replace(/^nullable\((.*)\)$/, '$1')
  if (connType === 'sqlServer' && /^timestamp\b/.test(name)) return // rowversion
  if (/^date\b/.test(name)) return connType === 'oracle' ? 'datetime' : 'date'
  if (/^date32\b/.test(name)) return 'date'
  if (/^(time|time64|timetz)\b/.test(name)) return 'time'
  if (/^(datetime|datetime2|datetime64|datetimeoffset|smalldatetime|timestamp|timestamptz)\b/.test(name)) return 'datetime'
}
