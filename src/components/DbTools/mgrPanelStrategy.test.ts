import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectMgrPanelStrategy } from './mgrPanelStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

const memberSql = `SELECT MEMBER_ID, MEMBER_HOST, MEMBER_PORT, MEMBER_STATE, MEMBER_ROLE,
               COALESCE(MEMBER_VERSION, '') AS MEMBER_VERSION
              FROM performance_schema.replication_group_members
              ORDER BY MEMBER_ROLE, MEMBER_HOST`

test('MGR strategy preserves support matrix, reasons, and exact SQL for every ConnType', () => {
  for (const connType of connTypes) {
    const strategy = selectMgrPanelStrategy(connType)
    const reason = connType === 'mariadb'
      ? 'MariaDB 使用 Galera 集群而非 MySQL 组复制（MGR），无 performance_schema.replication_group_members；半同步变量名也不同。'
      : connType === 'tidb'
        ? 'TiDB 为分布式架构，使用 Raft 多副本，不支持 MySQL 的 MGR 组复制与半同步复制，相关视图不存在。'
        : connType === 'oceanBase'
          ? 'OceanBase 为分布式架构，使用 Paxos 多副本，不支持 MySQL 的 MGR 组复制与半同步复制，相关视图不存在。'
          : null
    assert.equal(strategy.supported, reason === null, connType)
    assert.equal(strategy.unsupportedReason, reason, connType)
    assert.equal(strategy.memberSql, memberSql, connType)
    assert.equal(strategy.semiSyncSql, `SHOW GLOBAL STATUS WHERE Variable_name LIKE 'Rpl_semi_sync%'`, connType)
    assert.deepEqual(strategy.mapMembers([['id', 'host', '3306', 'ONLINE', 'PRIMARY', '8.0']]), [
      { memberId: 'id', memberHost: 'host', memberPort: 3306, memberState: 'ONLINE', memberRole: 'PRIMARY', memberVersion: '8.0' },
    ], connType)
    assert.deepEqual(strategy.mapSemiSync([['status', 'ON']]), [{ name: 'status', value: 'ON' }], connType)
    assert.deepEqual(strategy.summarizeSemiSync([
      { name: 'Rpl_semi_sync_master_status', value: 'ON' },
      { name: 'Rpl_semi_sync_master_clients', value: '2' },
      { name: 'Rpl_semi_sync_master_no_tx', value: '3' },
    ]), { masterOn: true, clients: 2, txNoAck: 3 }, connType)
  }
})

test('MGR strategy preserves positional row mapping and null defaults', () => {
  const strategy = selectMgrPanelStrategy('mysql')
  assert.deepEqual(strategy.mapMembers([
    ['id-1', 'db.local', '3307', 'ONLINE', 'PRIMARY', '8.0.36'],
    [null, null, null, null, null, null],
  ]), [
    { memberId: 'id-1', memberHost: 'db.local', memberPort: 3307, memberState: 'ONLINE', memberRole: 'PRIMARY', memberVersion: '8.0.36' },
    { memberId: '', memberHost: '', memberPort: 0, memberState: '', memberRole: '', memberVersion: '' },
  ])
  assert.deepEqual(strategy.mapSemiSync([['Rpl_semi_sync_master_status', 'ON'], [null, null]]), [
    { name: 'Rpl_semi_sync_master_status', value: 'ON' }, { name: '', value: '' },
  ])
  assert.deepEqual(strategy.summarizeSemiSync([
    { name: 'Rpl_semi_sync_master_status', value: 'OFF' },
    { name: 'Rpl_semi_sync_master_clients', value: 'invalid' },
    { name: 'Rpl_semi_sync_master_no_tx', value: '4' },
    { name: 'Rpl_semi_sync_master_no_tx', value: '5' },
  ]), { masterOn: false, clients: Number.NaN, txNoAck: 5 })
})
