import type { ConnType } from '../../types'

export type DuckLakeFormat = 'iceberg' | 'delta'

export interface DuckLakeQueryResult {
  columns: string[]
  rows: (string | null)[][]
  rowsAffected: number
  executionTimeMs: number
}

type Invoke = <T>(command: string, args: Record<string, unknown>) => Promise<T>

interface PreviewInput {
  connectionId: string
  format: DuckLakeFormat
  path: string
  topN: number
  invoke: Invoke
  onStage: (stage: string) => void
}

interface DuckLakeFormatOption {
  value: DuckLakeFormat
  label: string
  ext: string
  scan: string
}

export interface DuckLakeSupportedStrategy {
  supported: true
  formats: readonly DuckLakeFormatOption[]
  preview: (input: PreviewInput) => Promise<{ sql: string; result: DuckLakeQueryResult }>
}

interface UnsupportedDuckLakeStrategy {
  supported: false
  message: string
}

export type DuckLakeStrategy = DuckLakeSupportedStrategy | UnsupportedDuckLakeStrategy

const FORMATS: readonly DuckLakeFormatOption[] = [
  { value: 'iceberg', label: 'Apache Iceberg', ext: 'iceberg', scan: 'iceberg_scan' },
  { value: 'delta', label: 'Delta Lake', ext: 'delta', scan: 'delta_scan' },
]

const UNSUPPORTED: UnsupportedDuckLakeStrategy = {
  supported: false,
  message: '当前数据库类型不支持数据湖查询',
}

const DUCKDB: DuckLakeSupportedStrategy = {
  supported: true,
  formats: FORMATS,
  async preview({ connectionId, format, path, topN, invoke, onStage }) {
    const selected = FORMATS.find(item => item.value === format)!
    onStage(`安装 ${selected.ext} 扩展…`)
    try {
      await invoke('duckdb_install_ext', { id: connectionId, extName: selected.ext })
    } catch (error) {
      throw new Error(`安装扩展失败：${error}`)
    }

    onStage(`加载 ${selected.ext} 扩展…`)
    await invoke('duckdb_load_ext', { id: connectionId, extName: selected.ext })

    onStage('读取数据…')
    const limit = Math.max(1, Math.min(10000, topN || 100))
    const escapedPath = path.replace(/'/g, "''")
    const sql = `SELECT * FROM ${selected.scan}('${escapedPath}') LIMIT ${limit}`
    const result = await invoke<DuckLakeQueryResult>('duckdb_query', { id: connectionId, sql, limit })
    return { sql, result }
  },
}

const STRATEGIES: Record<ConnType, DuckLakeStrategy> = {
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

export function selectDuckLakeStrategy(connType: ConnType): DuckLakeStrategy {
  return STRATEGIES[connType]
}
