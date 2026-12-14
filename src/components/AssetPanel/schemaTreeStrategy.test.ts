import assert from 'node:assert/strict'
import test from 'node:test'
import { selectSchemaTreeStrategy } from './schemaTreeStrategy.ts'

const connTypes = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
] as const

test('selects a strategy for every connection type and preserves routine preview support', () => {
  for (const connType of connTypes) {
    const strategy = selectSchemaTreeStrategy(connType)
    assert.equal(strategy.connType, connType)
    assert.equal(strategy.supportsRoutineDefinitionPreview, ['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(connType))
    assert.equal(
      strategy.routineDefinitionPreview('function', 'f"n'),
      ['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(connType)
        ? 'SHOW CREATE FUNCTION `f"n`;'
        : null,
      `routine definition preview for ${connType}`,
    )
    assert.equal(
      strategy.routineDefinitionPreview('procedure', 'p`n'),
      ['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(connType)
        ? 'SHOW CREATE PROCEDURE `p``n`;'
        : null,
      `procedure definition preview for ${connType}`,
    )
  }
})

test('generates the existing query preview SQL and preserves SQL Server schema argument behavior', () => {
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
    sqlServer: 'SELECT TOP 100 * FROM [ss].[t];',
    oracle: 'SELECT * FROM "t" FETCH FIRST 100 ROWS ONLY;',
  }
  for (const connType of connTypes) {
    assert.equal(
      selectSchemaTreeStrategy(connType).tableQueryPreview('t', 'database-is-not-qualified', 'ss'),
      expected[connType],
      `table query preview for ${connType}`,
    )
  }
  assert.equal(
    selectSchemaTreeStrategy('sqlServer').tableQueryPreview('t', 'database', undefined),
    'SELECT TOP 100 * FROM [t];',
  )
  assert.equal(selectSchemaTreeStrategy('mysql').tableQueryPreview('a`b', 'db'), 'SELECT * FROM `a``b` LIMIT 100;')
  assert.equal(selectSchemaTreeStrategy('sqlServer').tableQueryPreview('a]b', 'db'), 'SELECT TOP 100 * FROM [a]]b];')
  assert.equal(selectSchemaTreeStrategy('postgres').tableQueryPreview('a"b', 'db'), 'SELECT * FROM "a""b" LIMIT 100;')
})

test('builds the existing new-query session SQL only for MySQL and PostgreSQL families', () => {
  const expected: Record<(typeof connTypes)[number], string | undefined> = {
    local: undefined,
    ssh: undefined,
    mysql: 'USE `db`;',
    postgres: 'SET search_path TO "db";',
    sqlite: undefined,
    redis: undefined,
    tidb: 'USE `db`;',
    oceanBase: 'USE `db`;',
    mariadb: 'USE `db`;',
    kingBase: 'SET search_path TO "db";',
    openGauss: 'SET search_path TO "db";',
    clickHouse: undefined,
    mongodb: undefined,
    duckdb: undefined,
    sqlServer: undefined,
    oracle: undefined,
  }

  for (const connType of connTypes) {
    assert.equal(
      selectSchemaTreeStrategy(connType).newQuerySessionSql('db'),
      expected[connType],
      `new-query session SQL for ${connType}`,
    )
  }
  assert.equal(selectSchemaTreeStrategy('mysql').newQuerySessionSql('d`b'), 'USE `d``b`;')
  assert.equal(selectSchemaTreeStrategy('kingBase').newQuerySessionSql('d"b'), 'SET search_path TO "d""b";')
})

test('preserves create and drop database SQL for every connection type', () => {
  const expectedCreate: Record<(typeof connTypes)[number], string> = {
    local: 'CREATE DATABASE "db"',
    ssh: 'CREATE DATABASE "db"',
    mysql: 'CREATE DATABASE `db` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_bin',
    postgres: 'CREATE DATABASE "db"',
    sqlite: 'CREATE DATABASE "db"',
    redis: 'CREATE DATABASE "db"',
    tidb: 'CREATE DATABASE `db` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_bin',
    oceanBase: 'CREATE DATABASE `db` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_bin',
    mariadb: 'CREATE DATABASE `db` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_bin',
    kingBase: 'CREATE DATABASE "db"',
    openGauss: 'CREATE DATABASE "db"',
    clickHouse: 'CREATE DATABASE `db`',
    mongodb: 'CREATE DATABASE "db"',
    duckdb: 'CREATE DATABASE "db"',
    sqlServer: 'CREATE DATABASE [db]',
    oracle: 'CREATE DATABASE "db"',
  }
  for (const connType of connTypes) {
    const strategy = selectSchemaTreeStrategy(connType)
    assert.equal(strategy.createDatabase('db', 'utf8mb4', 'utf8mb4_bin'), expectedCreate[connType])
    assert.equal(strategy.dropDatabase('d]b'), `DROP DATABASE ${connType === 'sqlServer' ? '[d]]b]' : ['mysql', 'mariadb', 'tidb', 'oceanBase', 'clickHouse'].includes(connType) ? '`d]b`' : '"d]b"'}`)
  }
  assert.equal(selectSchemaTreeStrategy('mysql').createDatabase('db', 'utf8mb4', ''), 'CREATE DATABASE `db` DEFAULT CHARACTER SET utf8mb4')
})

test('preserves per-dialect rename SQL and SQL Server database/schema qualification', () => {
  const expected: Record<(typeof connTypes)[number], string> = {
    local: 'ALTER TABLE "db"."old" RENAME TO "new"',
    ssh: 'ALTER TABLE "db"."old" RENAME TO "new"',
    mysql: 'RENAME TABLE `db`.`old` TO `db`.`new`',
    postgres: 'ALTER TABLE "db"."old" RENAME TO "new"',
    sqlite: 'ALTER TABLE "db"."old" RENAME TO "new"',
    redis: 'ALTER TABLE "db"."old" RENAME TO "new"',
    tidb: 'RENAME TABLE `db`.`old` TO `db`.`new`',
    oceanBase: 'RENAME TABLE `db`.`old` TO `db`.`new`',
    mariadb: 'RENAME TABLE `db`.`old` TO `db`.`new`',
    kingBase: 'ALTER TABLE "db"."old" RENAME TO "new"',
    openGauss: 'ALTER TABLE "db"."old" RENAME TO "new"',
    clickHouse: 'ALTER TABLE `db`.`old` RENAME TO `new`',
    mongodb: 'ALTER TABLE "db"."old" RENAME TO "new"',
    duckdb: 'ALTER TABLE "db"."old" RENAME TO "new"',
    sqlServer: "EXEC [db].sys.sp_rename N'[ss].[old]', N'new', N'OBJECT';",
    oracle: 'RENAME "old" TO "new"',
  }
  for (const connType of connTypes) {
    assert.equal(
      selectSchemaTreeStrategy(connType).renameTable({ schema: 'db', table: 'old', newName: 'new', ssSchema: 'ss' }),
      expected[connType],
      `rename SQL for ${connType}`,
    )
  }
  assert.equal(
    selectSchemaTreeStrategy('sqlServer').renameTable({ schema: 'd]b', table: 'o]ld', newName: 'n\'ew', ssSchema: 's]s' }),
    "EXEC [d]]b].sys.sp_rename N'[s]]s].[o]]ld]', N'n''ew', N'OBJECT';",
  )
})

test('preserves truncate and drop table/view SQL including qualified SQL Server references', () => {
  for (const connType of connTypes) {
    const quote = connType === 'sqlServer' ? (name: string) => `[${name}]`
      : ['mysql', 'mariadb', 'tidb', 'oceanBase', 'clickHouse'].includes(connType) ? (name: string) => `\`${name}\``
        : (name: string) => `"${name}"`
    const ref = `${quote('db')}.${connType === 'sqlServer' ? `${quote('ss')}.` : ''}${quote('t')}`
    const strategy = selectSchemaTreeStrategy(connType)
    assert.equal(strategy.truncateTable('db', 't', 'ss'), connType === 'sqlite' ? `DELETE FROM ${ref}` : `TRUNCATE TABLE ${ref}`)
    assert.equal(strategy.dropTable('db', 't', false, 'ss'), `DROP TABLE ${ref}`)
    assert.equal(strategy.dropTable('db', 't', true, 'ss'), `DROP VIEW ${ref}`)
  }
  assert.equal(selectSchemaTreeStrategy('sqlServer').dropTable('d]b', 't]b', false, 's]s'), 'DROP TABLE [d]]b].[s]]s].[t]]b]')
  assert.equal(selectSchemaTreeStrategy('mysql').truncateTable('d`b', 't`b'), 'TRUNCATE TABLE `d``b`.`t``b`')
})

test('preserves table maintenance visibility and SQL for every connection type', () => {
  const mysqlTypes = ['mysql', 'mariadb', 'tidb', 'oceanBase']
  const optimizeTypes = ['mysql', 'mariadb', 'oceanBase']
  for (const connType of connTypes) {
    const strategy = selectSchemaTreeStrategy(connType)
    assert.equal(strategy.supportsTableMaintenance, mysqlTypes.includes(connType), `maintenance menu for ${connType}`)
    assert.equal(strategy.supportsOptimizeTable, optimizeTypes.includes(connType), `optimize item for ${connType}`)
    assert.equal(strategy.supportsCollationQuery, mysqlTypes.includes(connType), `collation controls for ${connType}`)
    assert.equal(
      strategy.optimizeTableSql('db', 't', 'ss'),
      optimizeTypes.includes(connType) ? 'OPTIMIZE TABLE `db`.`t`;' : null,
      `optimize SQL for ${connType}`,
    )
    assert.equal(
      strategy.analyzeTableSql('db', 't', 'ss'),
      mysqlTypes.includes(connType) ? 'ANALYZE TABLE `db`.`t`;' : null,
      `analyze SQL for ${connType}`,
    )
    assert.equal(
      strategy.checkTableSql('db', 't', 'ss'),
      mysqlTypes.includes(connType)
        ? `${connType === 'tidb' ? 'ADMIN CHECK TABLE' : 'CHECK TABLE'} \`db\`.\`t\`;`
        : null,
      `check SQL for ${connType}`,
    )
  }
  assert.equal(selectSchemaTreeStrategy('mysql').optimizeTableSql('d`b', 't`b'), 'OPTIMIZE TABLE `d``b`.`t``b`;')
  assert.equal(selectSchemaTreeStrategy('tidb').checkTableSql('d`b', 't`b'), 'ADMIN CHECK TABLE `d``b`.`t``b`;')
})

test('preserves SHOW COLLATION query support and charset escaping for every connection type', () => {
  const mysqlTypes = ['mysql', 'mariadb', 'tidb', 'oceanBase']
  for (const connType of connTypes) {
    assert.equal(
      selectSchemaTreeStrategy(connType).showCollationQuery("utf'8"),
      mysqlTypes.includes(connType) ? "SHOW COLLATION WHERE Charset = 'utf''8'" : null,
      `collation query for ${connType}`,
    )
  }
})

test('keeps SQL Server maintenance unsupported and preserves schema-qualified references', () => {
  const strategy = selectSchemaTreeStrategy('sqlServer')
  assert.equal(strategy.supportsTableMaintenance, false)
  assert.equal(strategy.supportsOptimizeTable, false)
  assert.equal(strategy.optimizeTableSql('d]b', 't]b', 's]s'), null)
  assert.equal(strategy.analyzeTableSql('d]b', 't]b', 's]s'), null)
  assert.equal(strategy.checkTableSql('d]b', 't]b', 's]s'), null)
  assert.equal(strategy.tableQueryPreview('t]b', 'd]b', 's]s'), 'SELECT TOP 100 * FROM [s]]s].[t]]b];')
})
