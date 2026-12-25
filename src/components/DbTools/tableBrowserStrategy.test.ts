import test from 'node:test'
import assert from 'node:assert/strict'
import type { ConnType } from '../../types/index.ts'
import {
  selectTableBrowserStrategy, temporalKind,
  type TableBrowserColumnMeta,
  type TableBrowserMetaResult,
} from './tableBrowserStrategy.ts'
import { buildIndexSql } from '../../utils/sqlDialect.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

const context = (connType: ConnType) => ({
  connType,
  schema: connType === 'sqlServer' ? 'db name' : connType === 'duckdb' ? 'catalog\x1fmain' : "sch'ema",
  table: connType === 'sqlite' ? 'tab"le' : "tab'le",
  ssSchema: connType === 'sqlServer' ? 'sales' : undefined,
})

test('table browser keeps the exact pagination and preview SQL for every ConnType', () => {
  for (const connType of connTypes) {
    const strategy = selectTableBrowserStrategy(connType)
    const ref = 'TABLE_REF'
    const args = { tableRef: ref, where: 'WHERE x = 1', order: 'ORDER BY x ASC', offset: 200, pageSize: 100 }
    const expectedPage = connType === 'oracle'
      ? 'SELECT * FROM TABLE_REF WHERE x = 1 ORDER BY x ASC OFFSET 200 ROWS FETCH NEXT 100 ROWS ONLY'
      : connType === 'sqlServer'
        ? 'SELECT * FROM TABLE_REF WHERE x = 1 ORDER BY x ASC OFFSET 200 ROWS FETCH NEXT 100 ROWS ONLY'
        : 'SELECT * FROM TABLE_REF WHERE x = 1 ORDER BY x ASC LIMIT 100 OFFSET 200'
    const expectedPreview = connType === 'oracle'
      ? 'SELECT * FROM TABLE_REF WHERE x = 1 ORDER BY x ASC FETCH FIRST 100 ROWS ONLY'
      : connType === 'sqlServer'
        ? 'SELECT TOP 100 * FROM TABLE_REF WHERE x = 1 ORDER BY x ASC'
        : 'SELECT * FROM TABLE_REF WHERE x = 1 ORDER BY x ASC LIMIT 100'

    assert.equal(strategy.buildPageSql(args), expectedPage, connType)
    assert.equal(strategy.buildPreviewSql(args), expectedPreview, connType)
    assert.equal(strategy.buildOpenQuerySql(ref), connType === 'oracle'
      ? 'SELECT * FROM TABLE_REF FETCH FIRST 100 ROWS ONLY;'
      : connType === 'sqlServer'
        ? 'SELECT TOP 100 * FROM TABLE_REF;'
        : 'SELECT * FROM TABLE_REF LIMIT 100;', connType)
  }

  const sqlServerWithoutOrder = selectTableBrowserStrategy('sqlServer').buildPageSql({
    tableRef: 'T', where: '', order: '', offset: 0, pageSize: 50,
  })
  assert.equal(sqlServerWithoutOrder, 'SELECT * FROM T  ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 50 ROWS ONLY')
})

test('table browser preserves MySQL and non-MySQL LIKE escaping', () => {
  for (const connType of ['mysql', 'mariadb', 'tidb', 'oceanBase'] as ConnType[]) {
    assert.equal(
      selectTableBrowserStrategy(connType).buildLikeValue("a'b%c_d"),
      "'%a''b\\%c\\_d%'",
      connType,
    )
  }
  for (const connType of ['postgres', 'kingBase', 'openGauss', 'sqlite', 'duckdb', 'clickHouse', 'sqlServer', 'oracle', 'local', 'ssh', 'redis', 'mongodb'] as ConnType[]) {
    assert.equal(
      selectTableBrowserStrategy(connType).buildLikeValue("a'b%c_d"),
      "'%a''b!%c!_d%' ESCAPE '!'",
      connType,
    )
  }
})

test('column metadata SQL keeps the existing support matrix and per-database syntax', () => {
  const unsupported: ConnType[] = ['local', 'ssh', 'redis', 'mongodb']
  for (const connType of unsupported) {
    assert.equal(selectTableBrowserStrategy(connType).buildColumnMetaSql(context(connType)), null, connType)
    assert.equal(selectTableBrowserStrategy(connType).buildDetailColumnsSql(context(connType)), null, connType)
    assert.equal(selectTableBrowserStrategy(connType).buildDetailIndexesSql(context(connType)), null, connType)
  }

  assert.match(selectTableBrowserStrategy('mysql').buildColumnMetaSql(context('mysql'))!, /FROM information_schema\.COLUMNS WHERE TABLE_SCHEMA='sch''ema' AND TABLE_NAME='tab''le'/)
  assert.match(selectTableBrowserStrategy('postgres').buildColumnMetaSql(context('postgres'))!, /FROM information_schema\.columns c/)
  assert.match(selectTableBrowserStrategy('oracle').buildColumnMetaSql(context('oracle'))!, /FROM ALL_TAB_COLUMNS c/)
  assert.match(selectTableBrowserStrategy('sqlite').buildColumnMetaSql(context('sqlite'))!, /^PRAGMA table_xinfo\("tab""le"\)$/)
  assert.match(selectTableBrowserStrategy('duckdb').buildColumnMetaSql(context('duckdb'))!, /table_catalog='catalog'/)
  assert.match(selectTableBrowserStrategy('clickHouse').buildColumnMetaSql(context('clickHouse'))!, /FROM system\.columns WHERE database='sch''ema'/)
  assert.match(selectTableBrowserStrategy('sqlServer').buildColumnMetaSql(context('sqlServer'))!, /FROM \[db name\]\.INFORMATION_SCHEMA\.COLUMNS c/)

  assert.equal(selectTableBrowserStrategy('mysql').buildDetailColumnsSql(context('mysql')), 'SHOW FULL COLUMNS FROM `sch\'ema`.`tab\'le`')
  assert.match(selectTableBrowserStrategy('postgres').buildDetailColumnsSql(context('postgres'))!, /pg_catalog\.pg_description/)
  assert.match(selectTableBrowserStrategy('oracle').buildDetailColumnsSql(context('oracle'))!, /FROM ALL_TAB_COLUMNS/)
  assert.match(selectTableBrowserStrategy('sqlite').buildDetailColumnsSql(context('sqlite'))!, /^PRAGMA table_info\("tab""le"\)$/)
  assert.match(selectTableBrowserStrategy('duckdb').buildDetailColumnsSql(context('duckdb'))!, /FROM information_schema\.columns/)
  assert.match(selectTableBrowserStrategy('clickHouse').buildDetailColumnsSql(context('clickHouse'))!, /FROM system\.columns/)
  assert.match(selectTableBrowserStrategy('sqlServer').buildDetailColumnsSql(context('sqlServer'))!, /FROM \[db name\]\.INFORMATION_SCHEMA\.COLUMNS c/)

  for (const connType of connTypes) {
    const { schema, table, ssSchema } = context(connType)
    assert.equal(
      selectTableBrowserStrategy(connType).buildDetailIndexesSql(context(connType)),
      buildIndexSql(connType, schema, table, ssSchema),
      `index SQL route: ${connType}`,
    )
  }
})

test('column metadata result mapping preserves each database result shape', () => {
  const mysql = selectTableBrowserStrategy('mysql').mapColumnMeta({ rows: [['id', 'bigint', 'PRI', '主键', 'NO', null, 'auto_increment']] })
  assert.deepEqual(mysql, { id: { type: 'bigint', key: 'PRI', comment: '主键', nullable: 'NO', def: null, extra: 'auto_increment' } })

  const pg = selectTableBrowserStrategy('postgres').mapColumnMeta({ rows: [['id', 'integer', 'PRI', '主键', 'NO', 'nextval()', 'ALWAYS', 'YES']] })
  assert.deepEqual(pg, { id: { type: 'integer', key: 'PRI', comment: '主键', nullable: 'NO', def: 'nextval()', extra: 'GENERATED IDENTITY' } })

  const oracle = selectTableBrowserStrategy('oracle').mapColumnMeta({ rows: [['ID', 'NUMBER', 'PRI', null, 'N', null]] })
  assert.deepEqual(oracle, { ID: { type: 'NUMBER', key: 'PRI', comment: '', nullable: 'N', def: null, extra: '' } })

  const duckdb = selectTableBrowserStrategy('duckdb').mapColumnMeta({ rows: [['id', 'INTEGER', 'PRI', '', 'NO', null]] })
  assert.deepEqual(duckdb, { id: { type: 'INTEGER', key: 'PRI', comment: '', nullable: 'NO', def: null, extra: '' } })

  const clickHouse = selectTableBrowserStrategy('clickHouse').mapColumnMeta({ rows: [['id', 'Nullable(Int64)', 'PRI', '', 'YES', '']] })
  assert.deepEqual(clickHouse, { id: { type: 'Nullable(Int64)', key: 'PRI', comment: '', nullable: 'YES', def: '', extra: '' } })

  const sqlServer = selectTableBrowserStrategy('sqlServer').mapColumnMeta({ rows: [['id', 'int', 'PRI', '编号', 'NO', null]] })
  assert.deepEqual(sqlServer, { id: { type: 'int', key: 'PRI', comment: '编号', nullable: 'NO', def: null, extra: '' } })

  const sqlite: TableBrowserMetaResult = {
    columns: ['cid', 'name', 'type', 'notnull', 'dflt_value', 'pk', 'hidden'],
    rows: [['0', 'id', 'INTEGER', '1', null, '1', '0'], ['1', 'name', 'TEXT', '0', "'x'", '0', '2']],
  }
  const sqliteMeta: Record<string, TableBrowserColumnMeta> = selectTableBrowserStrategy('sqlite').mapColumnMeta(sqlite)
  assert.deepEqual(sqliteMeta, {
    id: { type: 'INTEGER', key: 'PRI', comment: '', nullable: 'NO', def: null, extra: '' },
    name: { type: 'TEXT', key: '', comment: '', nullable: 'YES', def: "'x'", extra: 'GENERATED' },
  })

  for (const connType of ['local', 'ssh', 'redis', 'mongodb'] as ConnType[]) {
    assert.deepEqual(selectTableBrowserStrategy(connType).mapColumnMeta({ rows: [['ignored']] }), {}, connType)
  }
})

test('table browser preserves maintenance and clear-table support branches', () => {
  for (const connType of ['mysql', 'mariadb', 'tidb', 'oceanBase'] as ConnType[]) {
    const strategy = selectTableBrowserStrategy(connType)
    assert.equal(strategy.maintenanceSupported, true, connType)
    assert.equal(strategy.optimizeSupported, connType !== 'tidb', connType)
    assert.equal(strategy.buildMaintenanceSql('ANALYZE', '`db`.`t`'), 'ANALYZE TABLE `db`.`t`;', connType)
    assert.equal(strategy.buildMaintenanceSql('CHECK', '`db`.`t`'), connType === 'tidb' ? 'ADMIN CHECK TABLE `db`.`t`;' : 'CHECK TABLE `db`.`t`;', connType)
  }
  for (const connType of connTypes.filter(type => !['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(type))) {
    const strategy = selectTableBrowserStrategy(connType)
    assert.equal(strategy.maintenanceSupported, false, connType)
    assert.equal(strategy.buildMaintenanceSql('ANALYZE', 'T'), null, connType)
  }
  assert.equal(selectTableBrowserStrategy('sqlite').buildClearTableSql('"t"'), 'DELETE FROM "t";')
  for (const connType of connTypes.filter(type => type !== 'sqlite')) {
    assert.equal(selectTableBrowserStrategy(connType).buildClearTableSql('T'), 'TRUNCATE TABLE T;', connType)
  }
})

test('unknown ConnType uses the explicit unsupported adapter path', () => {
  const strategy = selectTableBrowserStrategy('legacy-db')
  assert.equal(strategy.buildColumnMetaSql({ connType: 'legacy-db', schema: 's', table: 't' }), null)
  assert.equal(strategy.buildDetailColumnsSql({ connType: 'legacy-db', schema: 's', table: 't' }), null)
  assert.deepEqual(strategy.mapColumnMeta({ rows: [['ignored']] }), {})
  assert.equal(selectTableBrowserStrategy('ORACLE').buildOpenQuerySql('T'), 'SELECT * FROM T FETCH FIRST 100 ROWS ONLY;')
})

test('按列声明识别日期和时间编辑器，保留不同数据库的类型含义', () => {
  for (const engine of ['mysql', 'mariadb', 'tidb', 'oceanBase']) {
    assert.equal(temporalKind(engine, 'DATE'), 'date')
    assert.equal(temporalKind(engine, 'time(6)'), 'time')
    assert.equal(temporalKind(engine, 'datetime(3)'), 'datetime')
    assert.equal(temporalKind(engine, 'timestamp'), 'datetime')
    assert.equal(temporalKind(engine, "enum('date','time')"), undefined)
  }
  for (const engine of ['postgres', 'kingBase', 'openGauss']) {
    assert.equal(temporalKind(engine, 'timestamp with time zone'), 'datetime')
    assert.equal(temporalKind(engine, 'time without time zone'), 'time')
  }
  assert.equal(temporalKind('sqlServer', 'timestamp'), undefined)
  assert.equal(temporalKind('sqlServer', 'datetime2'), 'datetime')
  assert.equal(temporalKind('oracle', 'DATE'), 'datetime')
  assert.equal(temporalKind('clickHouse', 'Nullable(DateTime64(3))'), 'datetime')
  assert.equal(temporalKind('sqlite', 'DATE'), 'date')
  assert.equal(temporalKind('sqlite', 'TEXT'), undefined)
})
