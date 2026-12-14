import assert from 'node:assert/strict'
import test from 'node:test'
import { buildOnlineAlterSql, onlineDdlTableQuery, supportsOnlineDdl } from './onlineDdlStrategy.ts'

test('online DDL is available only for MySQL and MariaDB connections', () => {
  assert.equal(supportsOnlineDdl('mysql'), true)
  assert.equal(supportsOnlineDdl('mariadb'), true)
  for (const connType of ['tidb', 'oceanBase', 'postgres', 'redis', 'mongodb']) {
    assert.equal(supportsOnlineDdl(connType), false, connType)
  }
})

test('builds MySQL metadata query and quotes schema values', () => {
  assert.match(onlineDdlTableQuery("tenant'one"), /tenant''one/)
  assert.match(onlineDdlTableQuery('app'), /TABLE_TYPE = 'BASE TABLE'/)
})

test('builds ALTER SQL with connection specific identifier quoting', () => {
  assert.equal(
    buildOnlineAlterSql('mysql', 'sales', 'order`items', 'ADD COLUMN flag INT', 'INPLACE', 'NONE'),
    'ALTER TABLE `sales`.`order``items`\n  ADD COLUMN flag INT,\n  ALGORITHM=INPLACE, LOCK=NONE;',
  )
})
