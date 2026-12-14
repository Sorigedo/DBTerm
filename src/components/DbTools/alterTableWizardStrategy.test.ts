import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types'
import { buildAlterWizardSql, buildDuckAlterStatements, selectAlterTableWizardStrategy, type AlterWizardColumn } from './alterTableWizardStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]
const added: AlterWizardColumn = {
  _id: 'new', _deleted: false, _isNew: true, name: 'new_col', dataType: 'VARCHAR(20)', nullable: false,
  defaultValue: "it's", comment: "owner's", key: '',
}

test('routes existing Alter wizard SQL for every ConnType and preserves dialect syntax', () => {
  for (const connType of connTypes) {
    const sql = buildAlterWizardSql('db', 'items', [added], connType, connType === 'mariadb')
    if (connType === 'sqlServer') assert.equal(sql, "ALTER TABLE [db]..[items] ADD [new_col] VARCHAR(20) DEFAULT 'it''s' NOT NULL;")
    else if (connType === 'oracle') assert.equal(sql, 'ALTER TABLE "db"."items" ADD ("new_col" VARCHAR(20) DEFAULT \'it\'\'s\' NOT NULL);')
    else if (['postgres','kingBase','openGauss'].includes(connType)) assert.equal(sql, 'ALTER TABLE "db"."items" ADD COLUMN "new_col" VARCHAR(20) NOT NULL DEFAULT \'it\'\'s\';')
    else {
      const quote = ['mysql','mariadb','tidb','oceanBase','clickHouse'].includes(connType) ? '`' : '"'
      assert.ok(sql.startsWith(`ALTER TABLE ${quote}db${quote}.${quote}items${quote}\n  ADD COLUMN `), connType)
      assert.ok(sql.includes("DEFAULT 'it''s'"), connType)
      assert.equal(sql.includes("COMMENT 'owner''s'"), ['mysql','mariadb','tidb','oceanBase'].includes(connType), connType)
    }
  }
})

test('preserves existing-column safety errors and the optional-ConnType default', () => {
  const existing: AlterWizardColumn = {
    ...added, _id: 'old', _isNew: false, name: 'changed',
    _original: { name: 'old', dataType: 'INT', nullable: true, defaultValue: '', comment: '' },
  }
  assert.ok(buildAlterWizardSql('db', 'items', [existing], 'mysql').startsWith('-- '))
  assert.equal(buildAlterWizardSql('db', 'items', [], undefined), '-- 无变更')
  assert.equal(buildAlterWizardSql('db', 'items', [], 'sqlite'), '-- 无变更')
})

test('DuckDB keeps its distinct multi-statement output and SQL Server quoting', () => {
  assert.deepEqual(buildDuckAlterStatements('main', 'items', [added]), [
    `ALTER TABLE "main"."items" ADD COLUMN "new_col" VARCHAR(20) NOT NULL DEFAULT 'it''s';`,
  ])
  assert.equal(buildAlterWizardSql('d]b', 'items', [added], 'sqlServer'), "ALTER TABLE [d]]b]..[items] ADD [new_col] VARCHAR(20) DEFAULT 'it''s' NOT NULL;")
})

test('routes MariaDB SHOW CREATE TABLE and PERIOD decoding through its strategy', () => {
  const maria = selectAlterTableWizardStrategy('mariadb').mariaPeriodMetadata
  assert.ok(maria)
  assert.equal(maria.buildQuery('db', 'items'), 'SHOW CREATE TABLE `db`.`items`')
  assert.deepEqual(maria.parse([['items', 'CREATE TABLE `items` (..., PERIOD FOR `apptime` (`start_at`, `end_at`))']]), [
    { name: 'apptime', start: 'start_at', end: 'end_at' },
  ])
  assert.deepEqual(maria.parse([['items', 'PERIOD FOR p1 (from1, to1), period for `p2` (`from2`, `to2`)']]), [
    { name: 'p1', start: 'from1', end: 'to1' },
    { name: 'p2', start: 'from2', end: 'to2' },
  ])
  assert.deepEqual(maria.parse([]), [])
  assert.equal(maria.buildQuery('d`b', 'it`em'), 'SHOW CREATE TABLE `d``b`.`it``em`')
  assert.equal(selectAlterTableWizardStrategy('mysql').mariaPeriodMetadata, null)
  assert.equal(selectAlterTableWizardStrategy('postgres').mariaPeriodMetadata, null)
})
