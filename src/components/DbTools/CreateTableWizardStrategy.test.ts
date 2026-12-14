import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types'
import { isMysqlFamily, qid, tableRef } from '../../utils/sqlDialect.ts'
import { selectCreateTableWizardStrategy, type CreateTableSqlInput, type CreateTableWizardColumn } from './CreateTableWizardStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

const column = (patch: Partial<CreateTableWizardColumn> = {}): CreateTableWizardColumn => ({
  _id: 'id', name: 'id', baseType: 'BIGINT', length: '', unsigned: false, nullable: false,
  primaryKey: true, autoIncrement: true, defaultType: 'none', defaultValue: '', comment: '', collation: '',
  ...patch,
})

const createInput = (cols: CreateTableWizardColumn[], extra: Partial<CreateTableSqlInput> = {}): CreateTableSqlInput => ({
  schema: 'db', table: 'items', comment: '', engine: 'InnoDB', charset: 'utf8mb4', collation: '',
  rowFormat: 'DEFAULT', autoIncStart: '1', cols, indexes: [], fkeys: [], triggers: [], ...extra,
})

test('selects an explicit wizard strategy for every ConnType and preserves reference quoting', () => {
  const triggerTypes: ConnType[] = ['mysql', 'mariadb', 'tidb', 'oceanBase']
  for (const connType of connTypes) {
    const strategy = selectCreateTableWizardStrategy(connType)
    assert.equal(strategy.connType, connType)
    assert.equal(strategy.route === 'mysql', triggerTypes.includes(connType), `${connType} trigger selector route`)
    assert.equal(isMysqlFamily(connType), strategy.route === 'mysql', `${connType} metadata query guard matches selector route`)
    assert.equal(strategy.route,
      ['mysql','mariadb','tidb','oceanBase'].includes(connType) ? 'mysql'
        : ['postgres','kingBase','openGauss'].includes(connType) ? 'postgres'
          : ['sqlite','duckdb','sqlServer','oracle','clickHouse'].includes(connType) ? connType
            : 'legacySqlFallback', connType)
    const sql = strategy.buildCreateSql(createInput([column({ autoIncrement: false, primaryKey: false, nullable: true })]))
    assert.ok(sql.startsWith(`CREATE TABLE ${tableRef(connType, 'db', 'items')} (`), connType)
    assert.ok(sql.includes(`${qid(connType, 'id')} BIGINT`), connType)
  }
})

test('routes trigger creation and structure edits only through the MySQL-family selector route', () => {
  const trigger = { _id: 'tr', name: 'tr_items', timing: 'AFTER' as const, event: 'INSERT' as const, body: 'SET @x = 1;' }
  const existingColumn = column({ autoIncrement: false, primaryKey: false, nullable: true })
  const create = createInput([existingColumn], { triggers: [trigger] })
  const edit = {
    schema: 'db', table: 'items', comment: '', engine: '', charset: '', collation: '', rowFormat: '', autoIncStart: '',
    cols: [existingColumn], origCols: [existingColumn], indexes: [], origIndexes: [], origEngine: '', origCharset: '', origCollation: '',
    origRowFormat: '', origAutoIncStart: '', origComment: '', tableOptionsLoaded: false, currentDdl: '',
    fkeys: [], origFkeys: [], triggers: [trigger], origTriggers: [],
  }

  for (const connType of connTypes) {
    const strategy = selectCreateTableWizardStrategy(connType)
    const expectsTriggerSql = ['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(connType)
    const createSql = strategy.buildCreateStatements(create).sql
    const editSql = strategy.buildStructureEditStatements(edit).map(statement => statement.sql).join('\n')
    assert.equal(createSql.includes('CREATE TRIGGER'), expectsTriggerSql, `${connType} create trigger routing`)
    assert.equal(editSql.includes('CREATE TRIGGER'), expectsTriggerSql, `${connType} edit trigger routing`)
  }
})

test('preserves MySQL table options, inline keys, column comments and trigger SQL', () => {
  const result = selectCreateTableWizardStrategy('mariadb').buildCreateStatements(createInput([
    column({ comment: "owner's" }),
  ], {
    comment: "table's", engine: 'Aria', charset: 'utf8mb3', collation: 'utf8mb3_bin', rowFormat: 'DYNAMIC', autoIncStart: '9',
    indexes: [{ _id: 'idx', name: 'idx_payload', columns: 'payload', unique: false, method: 'BTREE' }],
    triggers: [{ _id: 'tr', name: 'tr_items', timing: 'AFTER', event: 'INSERT', body: 'BEGIN\n  SET @x = 1;\nEND' }],
  }))
  const { sql } = result
  assert.ok(sql.includes("`id` BIGINT NOT NULL AUTO_INCREMENT COMMENT 'owner''s'"))
  assert.ok(sql.includes('  KEY `idx_payload` (`payload`)'))
  assert.ok(sql.includes('ENGINE=Aria DEFAULT CHARSET=utf8mb3 COLLATE=utf8mb3_bin ROW_FORMAT=DYNAMIC AUTO_INCREMENT=9'))
  assert.ok(sql.includes("COMMENT='table''s'"))
  assert.ok(sql.endsWith('CREATE TRIGGER `db`.`tr_items` AFTER INSERT\nON `db`.`items` FOR EACH ROW\nBEGIN\n  SET @x = 1;\nEND;'))
  assert.equal(result.statements.length, 2)
})

test('preserves SQLite inline autoincrement and PG identity, index and comment statements', () => {
  const sqlite = selectCreateTableWizardStrategy('sqlite').buildCreateSql(createInput([column({ baseType: 'INTEGER' })]))
  assert.ok(sqlite.includes('"id" INTEGER PRIMARY KEY AUTOINCREMENT'))
  assert.ok(!sqlite.includes('PRIMARY KEY ("id")'))

  const pg = selectCreateTableWizardStrategy('postgres').buildCreateSql(createInput([
    column({ comment: 'column note' }),
  ], {
    comment: 'table note',
    indexes: [{ _id: 'idx', name: 'idx_id', columns: 'id', unique: true, method: 'HASH' }],
  }))
  assert.ok(pg.includes('"id" BIGSERIAL NOT NULL'))
  assert.ok(pg.includes('CREATE UNIQUE INDEX "idx_id" ON "db"."items" USING HASH ("id");'))
  assert.ok(pg.includes('COMMENT ON TABLE "db"."items" IS \'table note\';'))
  assert.ok(pg.includes('COMMENT ON COLUMN "db"."items"."id" IS \'column note\';'))
})

test('preserves SQL Server and Oracle identity syntax without routing them through MySQL', () => {
  const sqlServer = selectCreateTableWizardStrategy('sqlServer').buildCreateSql(createInput([column()]))
  assert.ok(sqlServer.includes('[id] BIGINT NOT NULL IDENTITY(1,1)'))
  assert.ok(!sqlServer.includes('AUTO_INCREMENT'))

  const oracle = selectCreateTableWizardStrategy('oracle').buildCreateSql(createInput([column({ baseType: 'NUMBER' })]))
  assert.ok(oracle.includes('"id" NUMBER NOT NULL'))
  assert.ok(!oracle.includes('AUTO_INCREMENT'))
})

test('routes structure edits for every ConnType and retains dialect-specific statement forms', () => {
  const added: CreateTableWizardColumn = {
    ...column({ name: 'extra', baseType: 'VARCHAR', length: '40', autoIncrement: false, primaryKey: false, nullable: true }),
  }
  const input = {
    schema: 'db', table: 'items', comment: '', engine: '', charset: '', collation: '', rowFormat: '', autoIncStart: '',
    cols: [added], origCols: [], indexes: [], origIndexes: [], origEngine: '', origCharset: '', origCollation: '',
    origRowFormat: '', origAutoIncStart: '', origComment: '', tableOptionsLoaded: false, currentDdl: '',
  }
  for (const connType of connTypes) {
    const strategy = selectCreateTableWizardStrategy(connType)
    const sql = strategy.buildAlterSql(input)
    if (connType === 'sqlServer') assert.ok(sql.includes('ADD [extra] VARCHAR(40)'), connType)
    else if (connType === 'oracle') assert.ok(sql.includes('ADD COLUMN "extra" VARCHAR(40)'), connType)
    else if (['postgres', 'kingBase', 'openGauss'].includes(connType)) assert.ok(sql.includes('ADD COLUMN "extra" VARCHAR(40)'), connType)
    else {
      assert.ok(sql.includes(`ADD COLUMN ${qid(connType, 'extra')} VARCHAR(40)`), connType)
      assert.equal(sql.includes('ENGINE='), false, connType)
    }
  }
})

test('preserves unsupported or malformed DDL markers and ALTER validation errors', () => {
  const unsupportedTypeSql = selectCreateTableWizardStrategy('redis').buildCreateSql(createInput([column({ autoIncrement: false })]))
  assert.ok(unsupportedTypeSql.startsWith('CREATE TABLE "db"."items"'))
  assert.equal(selectCreateTableWizardStrategy('mysql').buildCreateSql(createInput([], { table: '' })), '-- 请填写表名（当前数据库：db）')
  assert.equal(selectCreateTableWizardStrategy('mysql').buildCreateSql(createInput([])), '-- 请至少填写一个字段名')

  const alter = selectCreateTableWizardStrategy('sqlite').buildAlterSql({
    schema: 'db', table: 'items', comment: '', engine: '', charset: '', collation: '', rowFormat: '', autoIncStart: '',
    cols: [], origCols: [], indexes: [], origIndexes: [], origEngine: '', origCharset: '', origCollation: '',
    origRowFormat: '', origAutoIncStart: '', origComment: '', tableOptionsLoaded: false, currentDdl: '',
  })
  assert.equal(alter, '-- 至少保留一个字段')

  const mysqlAlter = selectCreateTableWizardStrategy('mysql').buildAlterSql({
    schema: 'db', table: 'items', comment: '', engine: 'InnoDB', charset: 'utf8mb4', collation: '', rowFormat: 'DEFAULT', autoIncStart: '0',
    cols: [column()], origCols: [], indexes: [], origIndexes: [], origEngine: 'InnoDB', origCharset: 'utf8mb4', origCollation: '',
    origRowFormat: 'DEFAULT', origAutoIncStart: '1', origComment: '', tableOptionsLoaded: true, currentDdl: '',
  })
  assert.equal(mysqlAlter, '-- 自动递增值必须是大于等于 1 的整数')

  assert.throws(() => selectCreateTableWizardStrategy('clickHouse').buildStructureEditStatements({
    schema: 'db', table: 'items', comment: '', engine: '', charset: '', collation: '', rowFormat: '', autoIncStart: '',
    cols: [column({ autoIncrement: false })], origCols: [], indexes: [], origIndexes: [], origEngine: '', origCharset: '',
    origCollation: '', origRowFormat: '', origAutoIncStart: '', origComment: '', tableOptionsLoaded: false, currentDdl: '',
    fkeys: [{ _id: 'fk', name: 'fk', localCols: 'id', refTable: 'r', refCols: 'id', onDelete: 'RESTRICT', onUpdate: 'RESTRICT' }],
    origFkeys: [], triggers: [], origTriggers: [],
  }), /当前数据库不支持独立修改外键/)
})

test('routes MySQL metadata SQL and row decoding through the selected wizard strategy', () => {
  const mysql = selectCreateTableWizardStrategy('mysql').metadata
  const maria = selectCreateTableWizardStrategy('mariadb').metadata
  const tidb = selectCreateTableWizardStrategy('tidb').metadata
  const oceanBase = selectCreateTableWizardStrategy('oceanBase').metadata
  assert.ok(mysql)
  assert.ok(maria)
  assert.ok(tidb)
  assert.ok(oceanBase)
  assert.equal(mysql.charsetQuery, 'SHOW CHARACTER SET')
  assert.equal(mysql.collationsQuery, 'SHOW COLLATION')
  assert.equal(mysql.enginesQuery, 'SHOW ENGINES')
  assert.equal(mysql.buildColumnQuery('db', 'items'),
    'SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), CAST(IS_NULLABLE AS CHAR), CAST(COLUMN_KEY AS CHAR), CAST(COLUMN_DEFAULT AS CHAR), CAST(EXTRA AS CHAR), CAST(COLUMN_COMMENT AS CHAR), CAST(COLLATION_NAME AS CHAR) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=\'db\' AND TABLE_NAME=\'items\' ORDER BY ORDINAL_POSITION')
  assert.match(mysql.buildColumnQuery("d'b", "i'tem"), /TABLE_SCHEMA='d''b' AND TABLE_NAME='i''tem'/)
  assert.equal(mysql.buildTableOptionsQuery('db', 'items'),
    'SELECT ENGINE, TABLE_COLLATION, ROW_FORMAT, AUTO_INCREMENT, TABLE_COMMENT FROM information_schema.TABLES WHERE TABLE_SCHEMA=\'db\' AND TABLE_NAME=\'items\'')
  assert.deepEqual(mysql.parseColumnRows([['id', 'bigint(20) unsigned', 'NO', 'PRI', null, 'auto_increment', 'owner', 'utf8mb4_bin']]), [{
    name: 'id', baseType: 'BIGINT', length: '20', unsigned: true, nullable: false, primaryKey: true,
    autoIncrement: true, defaultType: 'none', defaultValue: '', comment: 'owner', collation: 'utf8mb4_bin',
  }])
  assert.deepEqual(mysql.parseIndexRows([['idx_items', 'id', '1', 'BTREE']]), [{ name: 'idx_items', columns: 'id', unique: true, indexType: 'BTREE' }])
  assert.deepEqual(mysql.parseCharsetRows([['zeta'], ['utf8mb4'], ['alpha'], ['utf8mb3']]), ['utf8mb4', 'utf8mb3', 'alpha', 'zeta'])
  assert.deepEqual(mysql.parseCollationRows([['z_bin'], ['a_bin'], ['a_default', null, null, 'Yes']]), {
    names: ['a_bin', 'a_default', 'z_bin'], defaultName: 'a_default',
  })
  assert.deepEqual(mysql.parseEngineRows([['Other', 'YES'], ['Nope', 'NO'], ['Default', 'DEFAULT']]), ['Default', 'Other'])
  assert.deepEqual(mysql.parseTableOptions(['Aria', 'utf8mb3_bin', 'dynamic', 17, 'note']), {
    engine: 'Aria', collation: 'utf8mb3_bin', rowFormat: 'DYNAMIC', autoIncrement: '17', comment: 'note',
  })
  assert.deepEqual(mysql.parseTableOptions(undefined), { engine: 'InnoDB', collation: '', rowFormat: 'DEFAULT', autoIncrement: '', comment: '' })
  assert.equal(maria.buildIndexQuery('db', 'items'), mysql.buildIndexQuery('db', 'items'))
  assert.equal(tidb.buildColumnQuery('db', 'items'), mysql.buildColumnQuery('db', 'items'))
  assert.equal(oceanBase.buildTableOptionsQuery('db', 'items'), mysql.buildTableOptionsQuery('db', 'items'))
  assert.equal(selectCreateTableWizardStrategy('postgres').metadata, null)
  assert.equal(selectCreateTableWizardStrategy('duckdb').metadata, null)
})
