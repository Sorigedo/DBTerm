import type { ConnType } from '../../types'

export interface DuckFileQueryResult {
  columns: string[]
  rows: (string | null)[][]
}

type Invoke = <T>(command: string, args: Record<string, unknown>) => Promise<T>

interface ReadOptions {
  delim: string
  header: boolean
  skip: number
  hive?: boolean
}

interface LoadPreviewInput {
  connectionId: string
  readExpr: string
  invoke: Invoke
}

interface ImportInput extends LoadPreviewInput {
  importName: string
  mode: 'table' | 'view'
}

export interface DuckFileQuerySupportedStrategy {
  supported: true
  fileInfo: (path: string) => { ext: string; fn: string; isCsv: boolean }
  buildReadSql: (path: string, opts: ReadOptions) => string
  buildSelectSql: (readExpr: string, limit?: number) => string
  buildImportSql: (importName: string, mode: 'table' | 'view', readExpr: string) => string
  loadPreview: (input: LoadPreviewInput) => Promise<{ schema: DuckFileQueryResult; preview: DuckFileQueryResult }>
  importObject: (input: ImportInput) => Promise<void>
}

interface UnsupportedDuckFileQueryStrategy {
  supported: false
  message: string
}

export type DuckFileQueryStrategy = DuckFileQuerySupportedStrategy | UnsupportedDuckFileQueryStrategy

const EXT_FUNC_MAP: Record<string, string> = {
  parquet: 'read_parquet',
  csv: 'read_csv_auto',
  tsv: 'read_csv_auto',
  json: 'read_json_auto',
  jsonl: 'read_json_auto',
  xlsx: 'read_excel',
  xls: 'read_excel',
}

function fileInfo(path: string) {
  const ext = path.replace(/[*?[\]]/g, '').split('.').pop()?.toLowerCase() ?? ''
  const fn = EXT_FUNC_MAP[ext] ?? 'read_parquet'
  return { ext, fn, isCsv: fn === 'read_csv_auto' }
}

function buildReadSql(path: string, opts: ReadOptions) {
  const normalizedPath = path.replace(/\\/g, '/').replace(/'/g, "''")
  const { fn } = fileInfo(path)
  if (fn === 'read_csv_auto') {
    const args = [`'${normalizedPath}'`]
    if (opts.delim !== 'auto') args.push(`delim='${opts.delim}'`)
    if (!opts.header) args.push('header=false')
    if (opts.skip > 0) args.push(`skip=${opts.skip}`)
    if (opts.hive) args.push('hive_partitioning=true')
    return `${fn}(${args.join(', ')})`
  }
  const args = [`'${normalizedPath}'`]
  if (opts.hive) args.push('hive_partitioning=true')
  return args.length > 1 ? `${fn}(${args.join(', ')})` : `${fn}('${normalizedPath}')`
}

function buildImportSql(importName: string, mode: 'table' | 'view', readExpr: string) {
  const escapedName = importName.trim().replace(/"/g, '""')
  const objectType = mode === 'table' ? 'TABLE' : 'VIEW'
  return `CREATE ${objectType} "${escapedName}" AS SELECT * FROM ${readExpr}`
}

const UNSUPPORTED: UnsupportedDuckFileQueryStrategy = {
  supported: false,
  message: '当前数据库类型不支持外部文件查询',
}

const DUCKDB: DuckFileQuerySupportedStrategy = {
  supported: true,
  fileInfo,
  buildReadSql,
  buildSelectSql: (readExpr, limit = 100) => `SELECT *\nFROM ${readExpr}\nLIMIT ${limit}`,
  buildImportSql,
  async loadPreview({ connectionId, readExpr, invoke }) {
    const [schema, preview] = await Promise.all([
      invoke<DuckFileQueryResult>('execute_query', {
        id: connectionId,
        sql: `DESCRIBE SELECT * FROM ${readExpr}`,
        limit: 200,
      }),
      invoke<DuckFileQueryResult>('execute_query', {
        id: connectionId,
        sql: `SELECT * FROM ${readExpr} LIMIT 5`,
        limit: 10,
      }),
    ])
    return { schema, preview }
  },
  async importObject({ connectionId, importName, mode, readExpr, invoke }) {
    const sql = buildImportSql(importName, mode, readExpr)
    await invoke('execute_query', { id: connectionId, sql })
  },
}

const STRATEGIES: Record<ConnType, DuckFileQueryStrategy> = {
  local: UNSUPPORTED,
  ssh: UNSUPPORTED,
  mysql: UNSUPPORTED,
  postgres: UNSUPPORTED,
  sqlite: UNSUPPORTED,
  redis: UNSUPPORTED,
  tidb: UNSUPPORTED,
  oceanBase: UNSUPPORTED,
  mariadb: UNSUPPORTED,
  kingBase: UNSUPPORTED,
  openGauss: UNSUPPORTED,
  clickHouse: UNSUPPORTED,
  mongodb: UNSUPPORTED,
  duckdb: DUCKDB,
  sqlServer: UNSUPPORTED,
  oracle: UNSUPPORTED,
}

export function selectDuckFileQueryStrategy(connType: ConnType): DuckFileQueryStrategy {
  return STRATEGIES[connType]
}
