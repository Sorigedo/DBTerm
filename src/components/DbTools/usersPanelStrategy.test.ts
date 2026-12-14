import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types'
import { selectUsersPanelStrategy } from './usersPanelStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]
const mysqlTypes: ConnType[] = ['mysql', 'mariadb', 'tidb', 'oceanBase']
const pgTypes: ConnType[] = ['postgres', 'kingBase', 'openGauss']

test('selects the existing privilege and user-management capability matrix for every ConnType', () => {
  for (const connType of connTypes) {
    const strategy = selectUsersPanelStrategy(connType)
    const isPg = pgTypes.includes(connType)
    const isMysql = mysqlTypes.includes(connType)

    assert.equal(strategy.isPostgres, isPg, connType)
    assert.equal(strategy.isMysqlFamily, isMysql, connType)
    assert.equal(strategy.showAccountHost, !isPg, connType)
    assert.equal(strategy.canCreateUser, isPg || isMysql, connType)
    assert.equal(strategy.canLockUser, isMysql, connType)
    assert.deepEqual(strategy.privileges, isPg
      ? ['SELECT', 'INSERT', 'UPDATE', 'DELETE', 'TRUNCATE', 'REFERENCES', 'TRIGGER']
      : [
          'SELECT', 'INSERT', 'UPDATE', 'DELETE', 'CREATE', 'DROP', 'ALTER', 'INDEX',
          'CREATE VIEW', 'SHOW VIEW', 'TRIGGER', 'EVENT', 'EXECUTE', 'CREATE ROUTINE',
          'ALTER ROUTINE', 'REFERENCES', 'LOCK TABLES', 'CREATE TEMPORARY TABLES',
        ], connType)
  }
})

test('preserves family-specific GRANT targets, account display, and exact preview SQL', () => {
  for (const connType of mysqlTypes) {
    const strategy = selectUsersPanelStrategy(connType)
    assert.equal(strategy.buildGrantTarget(connType, '*', '*'), '*.*', connType)
    assert.equal(strategy.buildGrantTarget(connType, 'app', '*'), '`app`.*', connType)
    assert.equal(strategy.buildGrantTarget(connType, 'app', 'orders'), '`app`.`orders`', connType)
    assert.equal(strategy.buildGrantTarget(connType, 'app`db', 'ta`ble'), '`app``db`.`ta``ble`', connType)
    assert.equal(strategy.buildGrantAccount(connType, 'reader', '%'), "'reader'@'%'", connType)
    assert.equal(strategy.buildGrantPreview(connType, {
      privilege: 'SELECT, UPDATE', database: 'app', table: 'orders',
      username: 'reader', host: '%', withGrant: true,
    }), "GRANT SELECT, UPDATE ON `app`.`orders` TO 'reader'@'%' WITH GRANT OPTION", connType)
  }

  for (const connType of pgTypes) {
    const strategy = selectUsersPanelStrategy(connType)
    assert.equal(strategy.buildGrantTarget(connType, '*', '*'), 'ALL TABLES IN SCHEMA "public"', connType)
    assert.equal(strategy.buildGrantTarget(connType, 'app', '*'), 'ALL TABLES IN SCHEMA "app"', connType)
    assert.equal(strategy.buildGrantTarget(connType, 'app', 'orders'), '"app"."orders"', connType)
    assert.equal(strategy.buildGrantTarget(connType, 'app"db', 'ta"ble'), '"app""db"."ta""ble"', connType)
    assert.equal(strategy.buildGrantAccount(connType, 'reader', 'ignored'), '"reader"', connType)
    assert.equal(strategy.buildGrantPreview(connType, {
      privilege: 'SELECT, UPDATE', database: 'app', table: 'orders',
      username: 'reader', host: 'ignored', withGrant: true,
    }), 'GRANT SELECT, UPDATE ON "app"."orders" TO "reader" WITH GRANT OPTION', connType)
  }
})

test('keeps user host defaults and system-account filtering for each family', () => {
  for (const connType of mysqlTypes) {
    const strategy = selectUsersPanelStrategy(connType)
    assert.equal(strategy.createUserHost('  db.example  '), 'db.example', connType)
    assert.equal(strategy.createUserHost('  '), '%', connType)
    assert.equal(strategy.isSystemUser('MARIADB.SYS'), true, connType)
    assert.equal(strategy.isSystemUser('mysql.session'), true, connType)
    assert.equal(strategy.isSystemUser('pg_catalog'), false, connType)
  }
  for (const connType of pgTypes) {
    const strategy = selectUsersPanelStrategy(connType)
    assert.equal(strategy.createUserHost('ignored-host'), '%', connType)
    assert.equal(strategy.isSystemUser('PG_catalog'), true, connType)
    assert.equal(strategy.isSystemUser('mysql.session'), false, connType)
  }
})

test('preserves MySQL-style preview fallback while unsupported types keep user controls disabled', () => {
  for (const connType of ['local', 'ssh', 'sqlite', 'redis', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle', 'unknown-db']) {
    const strategy = selectUsersPanelStrategy(connType)
    assert.equal(strategy.isPostgres, false, connType)
    assert.equal(strategy.isMysqlFamily, false, connType)
    assert.equal(strategy.showAccountHost, true, connType)
    assert.equal(strategy.canCreateUser, false, connType)
    assert.equal(strategy.canLockUser, false, connType)
    assert.equal(strategy.createUserHost('  '), '%', connType)
    const expectedTarget = connType === 'sqlServer'
      ? '[app].[orders]'
      : connType === 'clickHouse' ? '`app`.`orders`' : '"app"."orders"'
    assert.equal(strategy.buildGrantTarget(connType, 'app', 'orders'), expectedTarget, connType)
    assert.equal(strategy.buildGrantAccount(connType, 'reader', 'localhost'), "'reader'@'localhost'", connType)
    assert.equal(strategy.isSystemUser('mysql.sys'), true, connType)
    assert.equal(strategy.isSystemUser('pg_catalog'), false, connType)
  }
})
