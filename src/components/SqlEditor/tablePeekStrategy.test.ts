import test from 'node:test'
import assert from 'node:assert/strict'
import type { ConnType } from '../../types/index.ts'
import { selectTablePeekStrategy } from './tablePeekStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

function quote(connType: ConnType, identifier: string): string {
  if (connType === 'sqlServer') return `[${identifier.replace(/]/g, ']]')}]`
  if (['postgres', 'kingBase', 'openGauss', 'sqlite', 'duckdb', 'oracle'].includes(connType)) {
    return `"${identifier.replace(/"/g, '""')}"`
  }
  return `\`${identifier.replace(/`/g, '``')}\``
}

test('TablePeek recent rows preserve per-ConnType SQL and primary-key ordering', () => {
  for (const connType of connTypes) {
    const strategy = selectTablePeekStrategy(connType)
    const target = 'TABLE_REF'
    const order = ` ORDER BY ${quote(connType, 'pk')} DESC, ${quote(connType, 'tenant')} DESC`
    const expected = connType === 'sqlServer'
      ? `SELECT TOP 50 * FROM ${target}${order}`
      : connType === 'oracle'
        ? `SELECT * FROM ${target}${order} FETCH FIRST 50 ROWS ONLY`
        : `SELECT * FROM ${target}${order} LIMIT 50`

    assert.equal(strategy.buildRecentRowsSql(target, ['pk', 'tenant'], 50), expected, connType)
  }
})

test('TablePeek recent rows omit ordering when the table has no primary key', () => {
  assert.equal(
    selectTablePeekStrategy('sqlite').buildRecentRowsSql('"main"."orders"', [], 50),
    'SELECT * FROM "main"."orders" LIMIT 50',
  )
  assert.equal(selectTablePeekStrategy('oracle').buildRecentRowsSql('"APP"."ORDERS"', [], 50),
    'SELECT * FROM "APP"."ORDERS" FETCH FIRST 50 ROWS ONLY')
})

test('TablePeek primary-key identifiers preserve the existing escaping rules', () => {
  assert.equal(selectTablePeekStrategy('sqlServer').buildRecentRowsSql('T', ['a]b'], 50), 'SELECT TOP 50 * FROM T ORDER BY [a]]b] DESC')
  assert.equal(selectTablePeekStrategy('sqlite').buildRecentRowsSql('T', ['a"b'], 50), 'SELECT * FROM T ORDER BY "a""b" DESC LIMIT 50')
  assert.equal(selectTablePeekStrategy('mysql').buildRecentRowsSql('T', ['a`b'], 50), 'SELECT * FROM T ORDER BY `a``b` DESC LIMIT 50')
  assert.equal(selectTablePeekStrategy('redis').buildRecentRowsSql('T', ['a`b'], 50), 'SELECT * FROM T ORDER BY `a``b` DESC LIMIT 50')
})

test('TablePeek preview preserves the editor callback SQL and schema selection', () => {
  const cases: Array<[ConnType, string, string]> = [
    ['mysql', 'SELECT * FROM `sales`.`orders` LIMIT 50', 'SELECT * FROM `orders` LIMIT 50'],
    ['mariadb', 'SELECT * FROM `sales`.`orders` LIMIT 50', 'SELECT * FROM `orders` LIMIT 50'],
    ['tidb', 'SELECT * FROM `sales`.`orders` LIMIT 50', 'SELECT * FROM `orders` LIMIT 50'],
    ['oceanBase', 'SELECT * FROM `sales`.`orders` LIMIT 50', 'SELECT * FROM `orders` LIMIT 50'],
    ['sqlServer', 'SELECT TOP 50 * FROM [sales].[orders]', 'SELECT TOP 50 * FROM [orders]'],
    ['oracle', 'SELECT * FROM "sales"."orders" FETCH FIRST 50 ROWS ONLY', 'SELECT * FROM "orders" FETCH FIRST 50 ROWS ONLY'],
    ['postgres', 'SELECT * FROM "sales"."orders" LIMIT 50', 'SELECT * FROM "orders" LIMIT 50'],
    ['clickHouse', 'SELECT * FROM `sales`.`orders` LIMIT 50', 'SELECT * FROM `orders` LIMIT 50'],
  ]

  for (const [connType, qualified, currentSchema] of cases) {
    const strategy = selectTablePeekStrategy(connType)
    assert.equal(strategy.buildPreviewSql('sales', 'orders', 'public'), qualified, `${connType} qualified schema`)
    assert.equal(strategy.buildPreviewSql('PUBLIC', 'orders', 'public'), currentSchema, `${connType} current schema fallback`)
    assert.equal(strategy.buildPreviewSql('', 'orders', 'public'), currentSchema, `${connType} empty schema fallback`)
  }
})

test('TablePeek preview preserves the legacy SQL form for every ConnType', () => {
  const mysqlFamily = new Set<ConnType>(['mysql', 'mariadb', 'tidb', 'oceanBase', 'clickHouse'])

  for (const connType of connTypes) {
    const quoteIdentifier = connType === 'sqlServer'
      ? (identifier: string) => `[${identifier}]`
      : mysqlFamily.has(connType)
        ? (identifier: string) => `\`${identifier}\``
        : (identifier: string) => `"${identifier}"`
    const tableRef = `${quoteIdentifier('archive')}.${quoteIdentifier('events')}`
    const expected = connType === 'sqlServer'
      ? `SELECT TOP 50 * FROM ${tableRef}`
      : connType === 'oracle'
        ? `SELECT * FROM ${tableRef} FETCH FIRST 50 ROWS ONLY`
        : `SELECT * FROM ${tableRef} LIMIT 50`

    assert.equal(selectTablePeekStrategy(connType).buildPreviewSql('archive', 'events', 'main'), expected, connType)
  }
})

test('TablePeek preview retains legacy identifier quoting without adding escapes', () => {
  assert.equal(selectTablePeekStrategy('mysql').buildPreviewSql('s`ales', 'or`ders', 'public'), 'SELECT * FROM `s`ales`.`or`ders` LIMIT 50')
  assert.equal(selectTablePeekStrategy('sqlServer').buildPreviewSql('s]ales', 'or]ders', 'public'), 'SELECT TOP 50 * FROM [s]ales].[or]ders]')
  assert.equal(selectTablePeekStrategy('postgres').buildPreviewSql('s"ales', 'or"ders', 'public'), 'SELECT * FROM "s"ales"."or"ders" LIMIT 50')
})
