import assert from 'node:assert/strict'
import test from 'node:test'
import { selectSchemaBrowserStrategy } from './schemaBrowserStrategy.ts'

const connTypes = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
] as const

test('keeps table preview SQL and identifier escaping for every ConnType', () => {
  const expected: Record<(typeof connTypes)[number], string> = {
    local: 'SELECT * FROM "t" LIMIT 100;',
    ssh: 'SELECT * FROM "t" LIMIT 100;',
    mysql: 'SELECT * FROM `t` LIMIT 100;',
    postgres: 'SELECT * FROM "t" LIMIT 100;',
    sqlite: 'SELECT * FROM "t" LIMIT 100;',
    redis: 'SELECT * FROM "t" LIMIT 100;',
    tidb: 'SELECT * FROM `t` LIMIT 100;',
    oceanBase: 'SELECT * FROM `t` LIMIT 100;',
    mariadb: 'SELECT * FROM `t` LIMIT 100;',
    kingBase: 'SELECT * FROM "t" LIMIT 100;',
    openGauss: 'SELECT * FROM "t" LIMIT 100;',
    clickHouse: 'SELECT * FROM `t` LIMIT 100;',
    mongodb: 'SELECT * FROM "t" LIMIT 100;',
    duckdb: 'SELECT * FROM "t" LIMIT 100;',
    sqlServer: 'SELECT TOP 100 * FROM [t];',
    oracle: 'SELECT * FROM "t" FETCH FIRST 100 ROWS ONLY;',
  }
  for (const connType of connTypes) {
    const strategy = selectSchemaBrowserStrategy(connType)
    assert.equal(strategy.connType, connType)
    assert.equal(strategy.tablePreview('t'), expected[connType], `table preview for ${connType}`)
  }
  assert.equal(selectSchemaBrowserStrategy('mysql').tablePreview('a`b'), 'SELECT * FROM `a``b` LIMIT 100;')
  assert.equal(selectSchemaBrowserStrategy('postgres').tablePreview('a"b'), 'SELECT * FROM "a""b" LIMIT 100;')
  assert.equal(selectSchemaBrowserStrategy('sqlServer').tablePreview('a]b'), 'SELECT TOP 100 * FROM [a]]b];')
})

test('routes column details to SHOW only for the existing MySQL-family support matrix', () => {
  const showTypes = new Set(['mysql', 'mariadb', 'tidb', 'oceanBase'])
  for (const connType of connTypes) {
    const expected = showTypes.has(connType) ? 'SHOW FULL COLUMNS FROM `app`.`orders`' : null
    assert.equal(
      selectSchemaBrowserStrategy(connType).columnDetailSql('app', 'orders'),
      expected,
      `column detail route for ${connType}`,
    )
  }
  assert.equal(
    selectSchemaBrowserStrategy('mysql').columnDetailSql('d`b', 'a`b'),
    'SHOW FULL COLUMNS FROM `d``b`.`a``b`',
  )
  assert.equal(selectSchemaBrowserStrategy('mariadb').columnDetailSql('', 'orders'), 'SHOW FULL COLUMNS FROM `orders`')
})

test('preserves routine invocation and definition preview support per ConnType', () => {
  for (const connType of connTypes) {
    const strategy = selectSchemaBrowserStrategy(connType)
    const q = ['mysql', 'mariadb', 'tidb', 'oceanBase', 'clickHouse'].includes(connType)
      ? (name: string) => `\`${name}\``
      : connType === 'sqlServer' ? (name: string) => `[${name}]` : (name: string) => `"${name}"`
    assert.equal(strategy.routineCallPreview('function', 'f'), `SELECT ${q('f')}();`, `function call for ${connType}`)
    assert.equal(strategy.routineCallPreview('procedure', 'p'), `CALL ${q('p')}();`, `procedure call for ${connType}`)
    const showSupported = ['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(connType)
    assert.equal(
      strategy.routineDefinitionPreview('function', 'f'),
      showSupported ? `SHOW CREATE FUNCTION ${q('f')};` : null,
      `function definition support for ${connType}`,
    )
    assert.equal(
      strategy.routineDefinitionPreview('procedure', 'p'),
      showSupported ? `SHOW CREATE PROCEDURE ${q('p')};` : null,
      `procedure definition support for ${connType}`,
    )
  }
  assert.equal(selectSchemaBrowserStrategy('mysql').routineDefinitionPreview('procedure', 'p`n'), 'SHOW CREATE PROCEDURE `p``n`;')
  assert.equal(selectSchemaBrowserStrategy('postgres').routineDefinitionPreview('function', 'f'), null)
})

test('preserves view and routine drop SQL, while tables stay on the existing IPC path', () => {
  for (const connType of connTypes) {
    const quote = connType === 'sqlServer' ? (name: string) => `[${name}]`
      : ['mysql', 'mariadb', 'tidb', 'oceanBase', 'clickHouse'].includes(connType) ? (name: string) => `\`${name}\``
        : (name: string) => `"${name}"`
    const strategy = selectSchemaBrowserStrategy(connType)
    assert.equal(strategy.dropObject('table', 'db', 't'), null, `table deletion remains IPC for ${connType}`)
    const ref = connType === 'sqlServer' ? `${quote('db')}..${quote('v')}` : `${quote('db')}.${quote('v')}`
    assert.equal(strategy.dropObject('view', 'db', 'v'), `DROP VIEW ${ref};`, `view drop for ${connType}`)
    const routineRef = connType === 'sqlServer' ? `${quote('db')}..${quote('f')}` : `${quote('db')}.${quote('f')}`
    const procedureRef = connType === 'sqlServer' ? `${quote('db')}..${quote('p')}` : `${quote('db')}.${quote('p')}`
    assert.equal(strategy.dropObject('function', 'db', 'f'), `DROP FUNCTION ${routineRef};`, `function drop for ${connType}`)
    assert.equal(strategy.dropObject('procedure', 'db', 'p'), `DROP PROCEDURE ${procedureRef};`, `procedure drop for ${connType}`)
  }
  const mysql = selectSchemaBrowserStrategy('mysql')
  assert.equal(mysql.dropObject('function', 'd`b', 'f`n'), 'DROP FUNCTION `d``b`.`f``n`;')
  assert.equal(mysql.dropObject('procedure', 'd`b', 'p`n'), 'DROP PROCEDURE `d``b`.`p``n`;')
  assert.equal(selectSchemaBrowserStrategy('postgres').dropObject('procedure', 'd"b', 'p"n'), 'DROP PROCEDURE "d""b"."p""n";')
  assert.equal(selectSchemaBrowserStrategy('sqlServer').dropObject('view', 'd]b', 'v]n'), 'DROP VIEW [d]]b]..[v]]n];')
})
