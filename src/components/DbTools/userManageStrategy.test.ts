import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types'
import { selectUserManageStrategy } from './userManageStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes role management only to MariaDB for every ConnType', () => {
  for (const connType of connTypes) {
    const strategy = selectUserManageStrategy(connType)
    assert.equal(strategy.roles.supported, connType === 'mariadb', connType)
    assert.equal(strategy.roles.listSql, "SELECT User FROM mysql.user WHERE is_role = 'Y' ORDER BY User", connType)
  }
  assert.equal(selectUserManageStrategy('unknown-db').roles.supported, false)
})

test('preserves MariaDB role SQL, account quoting, NONE handling, and confirmation-ready text', () => {
  const roles = selectUserManageStrategy('mariadb').roles
  assert.equal(roles.create('role`name'), 'CREATE ROLE `role``name`')
  assert.equal(roles.drop('role`name'), 'DROP ROLE `role``name`')
  assert.equal(roles.grant('reader`role', "app'user", "host'name"), "GRANT `reader``role` TO 'app''user'@'host''name'")
  assert.equal(roles.setDefault('NONE', 'appuser', '%'), "SET DEFAULT ROLE NONE FOR 'appuser'@'%'")
  assert.equal(roles.setDefault('reader`role', 'appuser', '%'), "SET DEFAULT ROLE `reader``role` FOR 'appuser'@'%'")
})

test('preserves ConnType identifier quoting in fallback builders while keeping role support disabled', () => {
  for (const connType of connTypes.filter(type => type !== 'mariadb')) {
    const strategy = selectUserManageStrategy(connType)
    const quotedRole = connType === 'mysql' || connType === 'tidb' || connType === 'oceanBase' || connType === 'clickHouse'
      ? '`reader``role`'
      : connType === 'sqlServer' ? '[reader`role]' : '"reader`role"'
    assert.equal(strategy.roles.create('reader`role'), `CREATE ROLE ${quotedRole}`, connType)
    assert.equal(strategy.roles.drop('reader`role'), `DROP ROLE ${quotedRole}`, connType)
    assert.equal(strategy.roles.grant('reader`role', 'appuser', '%'), `GRANT ${quotedRole} TO 'appuser'@'%'`, connType)
    assert.equal(strategy.roles.setDefault('reader`role', 'appuser', '%'), `SET DEFAULT ROLE ${quotedRole} FOR 'appuser'@'%'`, connType)
    assert.equal(strategy.roles.setDefault('NONE', 'appuser', '%'), "SET DEFAULT ROLE NONE FOR 'appuser'@'%'")
  }
})
