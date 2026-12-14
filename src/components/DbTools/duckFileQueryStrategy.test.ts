import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectDuckFileQueryStrategy } from './duckFileQueryStrategy.ts'

const allConnTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes external file operations only to DuckDB', () => {
  for (const connType of allConnTypes) {
    assert.equal(selectDuckFileQueryStrategy(connType).supported, connType === 'duckdb', connType)
  }
})

test('preserves known reader functions and the unknown extension parquet fallback', () => {
  const strategy = selectDuckFileQueryStrategy('duckdb')
  assert.deepEqual(strategy.fileInfo('/data/table.PARQUET'), { ext: 'parquet', fn: 'read_parquet', isCsv: false })
  assert.deepEqual(strategy.fileInfo('/data/a.csv'), { ext: 'csv', fn: 'read_csv_auto', isCsv: true })
  assert.deepEqual(strategy.fileInfo('/data/a.unknown'), { ext: 'unknown', fn: 'read_parquet', isCsv: false })
  assert.deepEqual(strategy.fileInfo('/data/*.JSONL'), { ext: 'jsonl', fn: 'read_json_auto', isCsv: false })
  assert.deepEqual(strategy.fileInfo('/data/a.xls'), { ext: 'xls', fn: 'read_excel', isCsv: false })
})

test('preserves reader SQL, path escaping, CSV option order, and Hive options', () => {
  const strategy = selectDuckFileQueryStrategy('duckdb')
  assert.equal(
    strategy.buildReadSql("C:\\lake\\o'brien.csv", { delim: '|', header: false, skip: 3, hive: true }),
    "read_csv_auto('C:/lake/o''brien.csv', delim='|', header=false, skip=3, hive_partitioning=true)",
  )
  assert.equal(
    strategy.buildReadSql('/lake/**/*.parquet', { delim: 'auto', header: true, skip: 0, hive: true }),
    "read_parquet('/lake/**/*.parquet', hive_partitioning=true)",
  )
  assert.equal(
    strategy.buildReadSql('/lake/a.xlsx', { delim: 'auto', header: true, skip: 0, hive: false }),
    "read_excel('/lake/a.xlsx')",
  )
})

test('issues schema and preview queries concurrently with their original IPC arguments', async () => {
  const calls: Array<{ command: string; args: Record<string, unknown> }> = []
  const outcome = await selectDuckFileQueryStrategy('duckdb').loadPreview({
    connectionId: 'duck-1', readExpr: "read_csv_auto('/lake/a.csv')",
    invoke: async <T>(command: string, args: Record<string, unknown>): Promise<T> => {
      calls.push({ command, args })
      return { columns: ['v'], rows: [] } as T
    },
  })

  assert.deepEqual(calls, [
    { command: 'execute_query', args: { id: 'duck-1', sql: "DESCRIBE SELECT * FROM read_csv_auto('/lake/a.csv')", limit: 200 } },
    { command: 'execute_query', args: { id: 'duck-1', sql: "SELECT * FROM read_csv_auto('/lake/a.csv') LIMIT 5", limit: 10 } },
  ])
  assert.deepEqual(outcome.schema.columns, ['v'])
  assert.deepEqual(outcome.preview.columns, ['v'])
})

test('preserves table and view DDL identifier escaping and import IPC', async () => {
  const strategy = selectDuckFileQueryStrategy('duckdb')
  const readExpr = "read_parquet('/lake/a.parquet')"
  assert.equal(strategy.buildImportSql('odd"name', 'table', readExpr),
    'CREATE TABLE "odd""name" AS SELECT * FROM read_parquet(\'/lake/a.parquet\')')
  assert.equal(strategy.buildImportSql('odd"name', 'view', readExpr),
    'CREATE VIEW "odd""name" AS SELECT * FROM read_parquet(\'/lake/a.parquet\')')

  const calls: Array<{ command: string; args: Record<string, unknown> }> = []
  await strategy.importObject({
    connectionId: 'duck-1', importName: 'odd"name', mode: 'table', readExpr,
    invoke: async <T>(command: string, args: Record<string, unknown>): Promise<T> => {
      calls.push({ command, args })
      return undefined as T
    },
  })
  assert.deepEqual(calls, [{
    command: 'execute_query',
    args: { id: 'duck-1', sql: 'CREATE TABLE "odd""name" AS SELECT * FROM read_parquet(\'/lake/a.parquet\')' },
  }])
})

test('unsupported ConnTypes expose no file-query or import operations', () => {
  const strategy = selectDuckFileQueryStrategy('postgres')
  assert.equal(strategy.supported, false)
  if (!strategy.supported) assert.equal(strategy.message, '当前数据库类型不支持外部文件查询')
  assert.equal('fileInfo' in strategy, false)
  assert.equal('loadPreview' in strategy, false)
  assert.equal('importObject' in strategy, false)
})
