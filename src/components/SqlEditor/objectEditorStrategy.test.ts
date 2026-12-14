import assert from 'node:assert/strict'
import test from 'node:test'
import { selectObjectEditorStrategy } from './objectEditorStrategy.ts'

const connTypes = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
] as const

test('preserves view data preview SQL for every ConnType', () => {
  const expected: Record<(typeof connTypes)[number], string> = {
    local: 'SELECT * FROM "db"."v" LIMIT 100;',
    ssh: 'SELECT * FROM "db"."v" LIMIT 100;',
    mysql: 'SELECT * FROM `db`.`v` LIMIT 100;',
    postgres: 'SELECT * FROM "db"."v" LIMIT 100;',
    sqlite: 'SELECT * FROM "db"."v" LIMIT 100;',
    redis: 'SELECT * FROM "db"."v" LIMIT 100;',
    tidb: 'SELECT * FROM `db`.`v` LIMIT 100;',
    oceanBase: 'SELECT * FROM `db`.`v` LIMIT 100;',
    mariadb: 'SELECT * FROM `db`.`v` LIMIT 100;',
    kingBase: 'SELECT * FROM "db"."v" LIMIT 100;',
    openGauss: 'SELECT * FROM "db"."v" LIMIT 100;',
    clickHouse: 'SELECT * FROM `db`.`v` LIMIT 100;',
    mongodb: 'SELECT * FROM "db"."v" LIMIT 100;',
    duckdb: 'SELECT * FROM "db"."v" LIMIT 100;',
    sqlServer: 'SELECT TOP 100 * FROM [db]..[v];',
    oracle: 'SELECT * FROM "db"."v" FETCH FIRST 100 ROWS ONLY;',
  }
  for (const connType of connTypes) {
    assert.equal(selectObjectEditorStrategy(connType).viewDataPreview('db', 'v'), expected[connType], `view preview for ${connType}`)
  }
})

test('preserves identifier escaping and empty-schema preview fallback', () => {
  assert.equal(selectObjectEditorStrategy('mysql').viewDataPreview('d`b', 'v`n'), 'SELECT * FROM `d``b`.`v``n` LIMIT 100;')
  assert.equal(selectObjectEditorStrategy('postgres').viewDataPreview('d"b', 'v"n'), 'SELECT * FROM "d""b"."v""n" LIMIT 100;')
  assert.equal(selectObjectEditorStrategy('sqlServer').viewDataPreview('d]b', 'v]n'), 'SELECT TOP 100 * FROM [d]]b]..[v]]n];')
  assert.equal(selectObjectEditorStrategy('oracle').viewDataPreview('', 'v'), 'SELECT * FROM "v" FETCH FIRST 100 ROWS ONLY;')
  assert.equal(selectObjectEditorStrategy('sqlite').viewDataPreview('', 'v'), 'SELECT * FROM "v" LIMIT 100;')
})

test('keeps SQLite view replacement as the only generated object deletion SQL', () => {
  for (const connType of connTypes) {
    const strategy = selectObjectEditorStrategy(connType)
    for (const objType of ['view', 'function', 'procedure'] as const) {
      const expected = connType === 'sqlite' && objType === 'view' ? 'DROP VIEW IF EXISTS "v"' : null
      assert.equal(strategy.objectDeleteSql(objType, 'v'), expected, `${objType} deletion SQL for ${connType}`)
    }
  }
  assert.equal(selectObjectEditorStrategy('sqlite').objectDeleteSql('view', 'v"n'), 'DROP VIEW IF EXISTS "v""n"')
})

test('preserves routine query snippets for each dialect call form', () => {
  const params = [
    { mode: 'IN' as const, name: 'input', type: 'INT' },
    { mode: 'OUT' as const, name: 'output', type: 'VARCHAR(20)' },
    { mode: '' as const, name: 'plain', type: 'TEXT' },
  ]
  const args = '${/* input INT */}, @_out_output, ${/* plain TEXT */}'
  for (const connType of connTypes) {
    const strategy = selectObjectEditorStrategy(connType)
    const ref = connType === 'mysql' || connType === 'mariadb' || connType === 'tidb'
      || connType === 'oceanBase' || connType === 'clickHouse'
      ? '`db`.`routine`'
      : connType === 'sqlServer' ? '[db]..[routine]' : '"db"."routine"'
    assert.equal(
      strategy.routineInvocationSnippet('function', 'db', 'routine', params),
      connType === 'oracle'
        ? `SELECT ${ref}(${args}) AS 返回值 FROM DUAL;`
        : `SELECT ${ref}(${args}) AS 返回值;`,
      `function snippet for ${connType}`,
    )
    assert.equal(
      strategy.routineInvocationSnippet('procedure', 'db', 'routine', params),
      connType === 'oracle'
        ? `BEGIN\n  ${ref}(${args});\nEND;`
        : connType === 'sqlServer' ? `EXEC ${ref} ${args};` : `CALL ${ref}(${args});`,
      `procedure snippet for ${connType}`,
    )
  }
})

test('routine snippets preserve identifier escaping and empty schema behavior', () => {
  const strategy = selectObjectEditorStrategy('mysql')
  assert.equal(
    strategy.routineInvocationSnippet('procedure', 'd`b', 'r`n', []),
    'CALL `d``b`.`r``n`();',
  )
  assert.equal(
    selectObjectEditorStrategy('oracle').routineInvocationSnippet('function', '', 'f"n', []),
    'SELECT "f""n"() AS 返回值 FROM DUAL;',
  )
})
