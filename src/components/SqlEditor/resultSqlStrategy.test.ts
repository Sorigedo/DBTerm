import test from 'node:test'
import assert from 'node:assert/strict'
import type { ConnType } from '../../types/index.ts'
import {
  selectResultSqlStrategy,
  type ResultSqlChange,
} from './resultSqlStrategy.ts'
import { buildRollbackUpdates } from './rollbackSql.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

function bytesEqual(actual: string, expected: string, label: string) {
  assert.deepEqual([...Buffer.from(actual, 'utf8')], [...Buffer.from(expected, 'utf8')], label)
}

function quoted(connType: ConnType, identifier: string): string {
  if (['mysql', 'mariadb', 'tidb', 'oceanBase', 'clickHouse'].includes(connType)) {
    return `\`${identifier.replace(/`/g, '``')}\``
  }
  if (connType === 'sqlServer') return `[${identifier.replace(/]/g, ']]')}]`
  return `"${identifier.replace(/"/g, '""')}"`
}

function expectedTable(connType: ConnType): string {
  if (connType === 'sqlServer') return '[db]..[order]'
  return `${quoted(connType, 'db')}.${quoted(connType, 'order')}`
}

test('result SQL identifier, table reference, and staged change text match each ConnType byte for byte', () => {
  const changes: ResultSqlChange[] = [
    { type: 'insert', row: ['001', "O'Reilly", null] },
    { type: 'delete', pkValues: ['001', "O'Reilly"] },
    { type: 'update', col: 2, newVal: "it's", pkValues: ['001', "O'Reilly"] },
  ]

  for (const connType of connTypes) {
    const strategy = selectResultSqlStrategy(connType)
    const table = expectedTable(connType)
    bytesEqual(strategy.quoteIdentifier('odd]`"'), quoted(connType, 'odd]`"'), `${connType} identifier`)
    bytesEqual(strategy.tableRef('db', 'order'), table, `${connType} table`)

    const sql = [
      `INSERT INTO ${table} (${quoted(connType, 'id')}, ${quoted(connType, 'name')}, ${quoted(connType, 'note')}) VALUES (001, 'O''Reilly', NULL);`,
      `DELETE FROM ${table} WHERE ${quoted(connType, 'id')}=001 AND ${quoted(connType, 'name')}='O''Reilly';`,
      `UPDATE ${table} SET ${quoted(connType, 'note')}='it''s' WHERE ${quoted(connType, 'id')}=001 AND ${quoted(connType, 'name')}='O''Reilly';`,
    ]
    changes.forEach((change, index) => {
      bytesEqual(strategy.buildChangeSql(change, ['id', 'name', 'note'], 'db', 'order', ['id', 'name']), sql[index], `${connType} change ${change.type}`)
    })
  }
})

test('normal result literals preserve numeric detection, NULL, and quote escaping for every ConnType', () => {
  for (const connType of connTypes) {
    const strategy = selectResultSqlStrategy(connType)
    for (const [value, expected] of [
      [null, 'NULL'],
      ['-12.50', '-12.50'],
      ['1e3', "'1e3'"],
      ['001', '001'],
      ["a'b\\c", "'a''b\\c'"],
      ['中', "'中'"],
    ] as const) {
      bytesEqual(strategy.valueLiteral(value), expected, `${connType} literal ${String(value)}`)
    }
  }
})

test('selected row INSERT, focused row INSERT, and raw-column SQL export retain their exact formats', () => {
  for (const connType of connTypes) {
    const strategy = selectResultSqlStrategy(connType)
    const table = expectedTable(connType)
    bytesEqual(
      strategy.buildInsertSql(table, ['id', 'name'], ['001', "O'Reilly"]),
      `INSERT INTO ${table} (${quoted(connType, 'id')}, ${quoted(connType, 'name')}) VALUES (001, 'O''Reilly');`,
      `${connType} copied row INSERT`,
    )
    bytesEqual(
      strategy.buildInsertSql(quoted(connType, '?'), ['id', 'name'], [null, 'x']),
      `INSERT INTO ${quoted(connType, '?')} (${quoted(connType, 'id')}, ${quoted(connType, 'name')}) VALUES (NULL, 'x');`,
      `${connType} focused row fallback INSERT`,
    )
    bytesEqual(
      strategy.buildExportInsertSql('your_table', ['id', 'name'], [['001', "O'Reilly"]]),
      "INSERT INTO your_table (id, name) VALUES (001, 'O''Reilly');",
      `${connType} SQL export`,
    )
  }
})

test('rollback scalar formats retain MySQL UTF-8 hex, PostgreSQL E strings, SQL Server N strings, and generic quotes', () => {
  const expected: Record<ConnType, string> = {
    local: "'a''\\b'",
    ssh: "'a''\\b'",
    mysql: "CONVERT(X'61275c62' USING utf8mb4)",
    postgres: "E'a''\\\\b'",
    sqlite: "'a''\\b'",
    redis: "'a''\\b'",
    tidb: "CONVERT(X'61275c62' USING utf8mb4)",
    oceanBase: "CONVERT(X'61275c62' USING utf8mb4)",
    mariadb: "CONVERT(X'61275c62' USING utf8mb4)",
    kingBase: "E'a''\\\\b'",
    openGauss: "E'a''\\\\b'",
    clickHouse: "'a''\\b'",
    mongodb: "'a''\\b'",
    duckdb: "'a''\\b'",
    sqlServer: "N'a''\\b'",
    oracle: "'a''\\b'",
  }

  for (const connType of connTypes) {
    const strategy = selectResultSqlStrategy(connType)
    bytesEqual(strategy.rollbackLiteral("a'\\b"), expected[connType], `${connType} rollback literal`)
    bytesEqual(strategy.rollbackLiteral(null), 'NULL', `${connType} rollback NULL`)
    const utf8Expected = ['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(connType)
      ? "CONVERT(X'e4b8ad' USING utf8mb4)"
      : ['postgres', 'kingBase', 'openGauss'].includes(connType)
        ? "E'中'"
        : `${connType === 'sqlServer' ? 'N' : ''}'中'`
    bytesEqual(strategy.rollbackLiteral('中'), utf8Expected, `${connType} UTF-8 rollback literal`)
  }

  for (const connType of ['postgres', 'kingBase', 'openGauss'] as ConnType[]) {
    assert.throws(() => selectResultSqlStrategy(connType).rollbackLiteral(`a${String.fromCharCode(0)}b`), /文本包含零字节/, connType)
  }
  for (const connType of ['mysql', 'mariadb', 'tidb', 'oceanBase'] as ConnType[]) {
    bytesEqual(selectResultSqlStrategy(connType).rollbackLiteral(`a${String.fromCharCode(0)}b`), "CONVERT(X'610062' USING utf8mb4)", connType)
  }
})

test('rollback UPDATE and inverse INSERT preserve SQL bytes and ConnType identifiers', () => {
  for (const connType of connTypes) {
    const strategy = selectResultSqlStrategy(connType)
    const table = expectedTable(connType)
    bytesEqual(
      strategy.buildRollbackUpdateSql(table, [{ column: 'name', literal: strategy.rollbackLiteral('old') }], [
        { column: 'id', literal: strategy.rollbackLiteral('001') }, { column: 'scope', literal: null },
      ]),
      `UPDATE ${table} SET ${quoted(connType, 'name')} = ${strategy.rollbackLiteral('old')} WHERE ${quoted(connType, 'id')} = ${strategy.rollbackLiteral('001')} AND ${quoted(connType, 'scope')} IS NULL;`,
      `${connType} rollback UPDATE`,
    )
    bytesEqual(
      strategy.buildInsertSql(table, ['id', 'name'], ['001', 'old'], true),
      `INSERT INTO ${table} (${quoted(connType, 'id')}, ${quoted(connType, 'name')}) VALUES (${strategy.rollbackLiteral('001')}, ${strategy.rollbackLiteral('old')});`,
      `${connType} inverse INSERT`,
    )
  }
})

test('rollbackSql builds the exact ConnType UPDATE text through the complete rollback path', () => {
  for (const connType of connTypes) {
    const strategy = selectResultSqlStrategy(connType)
    const table = expectedTable(connType)
    const actual = buildRollbackUpdates(connType, table, ['id', 'name'], ['id'], { id: 'integer', name: 'text' }, [
      { type: 'update', absRow: 3, col: 1, oldVal: "O'Reilly", newVal: 'updated', pkValues: ['001'] },
    ])
    assert.equal(actual.length, 1, connType)
    bytesEqual(
      actual[0],
      `UPDATE ${table} SET ${quoted(connType, 'name')} = ${strategy.rollbackLiteral("O'Reilly")} WHERE ${quoted(connType, 'id')} = ${strategy.rollbackLiteral('001')};`,
      `${connType} rollbackSql output`,
    )
  }
})

test('unknown ConnType keeps the existing generic quote and identifier fallback', () => {
  const strategy = selectResultSqlStrategy('legacy-db')
  bytesEqual(strategy.quoteIdentifier('name'), '"name"', 'unknown identifier')
  bytesEqual(strategy.rollbackLiteral('a'), "'a'", 'unknown rollback literal')
})
