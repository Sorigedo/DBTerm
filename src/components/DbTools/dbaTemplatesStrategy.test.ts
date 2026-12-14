import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectDbaTemplatesStrategy } from './dbaTemplatesStrategy.ts'

test('selects the existing DBA template tags for every ConnType', () => {
  const expected: Record<ConnType, string[]> = {
    local: [],
    ssh: [],
    mysql: ['mysql', 'both'],
    postgres: ['pg', 'both'],
    sqlite: ['sqlite', 'both'],
    redis: [],
    tidb: ['mysql', 'tidb', 'both'],
    oceanBase: ['mysql', 'oceanbase', 'both'],
    mariadb: ['mysql', 'mariadb', 'both'],
    kingBase: ['pg', 'kingbase', 'both'],
    openGauss: ['pg', 'opengauss', 'both'],
    clickHouse: ['clickhouse', 'both'],
    mongodb: [],
    duckdb: ['duckdb', 'both'],
    sqlServer: ['sqlserver', 'both'],
    oracle: ['oracle', 'both'],
  }

  for (const [connType, tags] of Object.entries(expected) as [ConnType, string[]][]) {
    assert.deepEqual(selectDbaTemplatesStrategy(connType).databaseTags, tags, connType)
  }
})

test('unknown connection types expose no database-specific templates', () => {
  assert.deepEqual(selectDbaTemplatesStrategy('legacy-db').databaseTags, [])
})

test('preserves every template DB tag and its declared count', () => {
  const strategy = readFileSync(new URL('./dbaTemplatesStrategy.ts', import.meta.url), 'utf8').replace(/\r\n/g, '\n')
  const templates = strategy.match(/export const DBA_TEMPLATES: DbaTemplate\[\] = \[([\s\S]*?)\n\]\n/)
  assert.ok(templates, 'template data should live in the database strategy module')
  const counts = new Map<string, number>()

  for (const [, tag] of templates[1].matchAll(/\bdb:\s*'([^']+)'/g)) {
    counts.set(tag, (counts.get(tag) ?? 0) + 1)
  }

  assert.deepEqual(Object.fromEntries(counts), {
    clickhouse: 9,
    duckdb: 5,
    kingbase: 7,
    mariadb: 10,
    mysql: 11,
    oceanbase: 6,
    opengauss: 7,
    oracle: 8,
    pg: 15,
    sqlite: 5,
    sqlserver: 7,
    tidb: 8,
  })
})

test('finds the DBA template list in Windows CRLF checkouts', () => {
  const windowsStrategy = readFileSync(new URL('./dbaTemplatesStrategy.ts', import.meta.url), 'utf8')
    .replace(/\r\n/g, '\n')
    .replaceAll('\n', '\r\n')
    .replace(/\r\n/g, '\n')
  assert.ok(windowsStrategy.match(/export const DBA_TEMPLATES: DbaTemplate\[\] = \[([\s\S]*?)\n\]\n/))
})
