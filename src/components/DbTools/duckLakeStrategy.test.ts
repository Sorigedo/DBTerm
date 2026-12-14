import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectDuckLakeStrategy } from './duckLakeStrategy.ts'

const allConnTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes lake preview only to DuckDB and marks every other ConnType unsupported', () => {
  for (const connType of allConnTypes) {
    assert.equal(selectDuckLakeStrategy(connType).supported, connType === 'duckdb', connType)
  }
})

test('preserves the Iceberg and Delta extension allowlist and scan functions', () => {
  assert.deepEqual(selectDuckLakeStrategy('duckdb').formats, [
    { value: 'iceberg', label: 'Apache Iceberg', ext: 'iceberg', scan: 'iceberg_scan' },
    { value: 'delta', label: 'Delta Lake', ext: 'delta', scan: 'delta_scan' },
  ])
})

test('runs install, load, and query in order with escaped path and clamped limit', async () => {
  const calls: Array<{ command: string; args: Record<string, unknown> }> = []
  const stages: string[] = []
  const invoke = async <T>(command: string, args: Record<string, unknown>): Promise<T> => {
    calls.push({ command, args })
    return { columns: ['x'], rows: [['1']], rowsAffected: 1, executionTimeMs: 2 } as T
  }

  const outcome = await selectDuckLakeStrategy('duckdb').preview({
    connectionId: 'conn-1', format: 'delta', path: " /lake/o'brien ", topN: 20000,
    invoke, onStage: stage => stages.push(stage),
  })

  assert.deepEqual(calls, [
    { command: 'duckdb_install_ext', args: { id: 'conn-1', extName: 'delta' } },
    { command: 'duckdb_load_ext', args: { id: 'conn-1', extName: 'delta' } },
    { command: 'duckdb_query', args: { id: 'conn-1', sql: "SELECT * FROM delta_scan(' /lake/o''brien ') LIMIT 10000", limit: 10000 } },
  ])
  assert.deepEqual(stages, ['安装 delta 扩展…', '加载 delta 扩展…', '读取数据…'])
  assert.equal(outcome.sql, "SELECT * FROM delta_scan(' /lake/o''brien ') LIMIT 10000")
  assert.deepEqual(outcome.result.rows, [['1']])
})

test('uses the existing default limit when topN is zero', async () => {
  const calls: Array<{ command: string; args: Record<string, unknown> }> = []
  await selectDuckLakeStrategy('duckdb').preview({
    connectionId: 'c', format: 'iceberg', path: '/lake', topN: 0,
    invoke: async <T>(command: string, args: Record<string, unknown>): Promise<T> => {
      calls.push({ command, args })
      return { columns: [], rows: [], rowsAffected: 0, executionTimeMs: 0 } as T
    },
    onStage: () => {},
  })
  assert.deepEqual(calls[2], {
    command: 'duckdb_query',
    args: { id: 'c', sql: "SELECT * FROM iceberg_scan('/lake') LIMIT 100", limit: 100 },
  })
})

test('wraps extension installation errors but preserves load errors', async () => {
  const strategy = selectDuckLakeStrategy('duckdb')
  const installError = await strategy.preview({
    connectionId: 'c', format: 'iceberg', path: '/lake', topN: 100,
    invoke: async <T>(command: string) => {
      if (command === 'duckdb_install_ext') throw new Error('network down')
      return undefined as T
    },
    onStage: () => {},
  }).catch(error => error)
  assert.equal(installError.message, '安装扩展失败：Error: network down')

  const loadError = await strategy.preview({
    connectionId: 'c', format: 'iceberg', path: '/lake', topN: 100,
    invoke: async <T>(command: string) => {
      if (command === 'duckdb_load_ext') throw new Error('load denied')
      return undefined as T
    },
    onStage: () => {},
  }).catch(error => error)
  assert.equal(loadError.message, 'load denied')
})

test('unsupported ConnTypes expose only an explicit unsupported result', () => {
  const strategy = selectDuckLakeStrategy('postgres')
  assert.equal(strategy.supported, false)
  if (!strategy.supported) assert.equal(strategy.message, '当前数据库类型不支持数据湖查询')
  assert.equal('preview' in strategy, false)
})
