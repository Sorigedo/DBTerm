import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectReplicationPanelStrategy } from './replicationPanelStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('MariaDB replication extras route only to MariaDB and keep exact SQL', () => {
  for (const connType of connTypes) {
    const strategy = selectReplicationPanelStrategy(connType)
    const maria = connType === 'mariadb'
    assert.equal(strategy.isMaria, maria, connType)
    assert.equal(strategy.gtidSql, maria
      ? "SHOW GLOBAL VARIABLES WHERE Variable_name IN ('gtid_slave_pos','gtid_binlog_pos','gtid_current_pos')"
      : null, connType)
    assert.equal(strategy.channelsSql, maria ? 'SHOW ALL SLAVES STATUS' : null, connType)
    if (!maria) {
      assert.deepEqual(strategy.mapGtid([['gtid_current_pos', 'ignored']]), {
        slavePos: '', binlogPos: '', currentPos: '',
      }, connType)
      assert.deepEqual(strategy.mapChannels(['CONNECTION_NAME'], [['ignored']]), [], connType)
    }
  }
})

test('MariaDB GTID mapping preserves row names, duplicate overwrite, and null defaults', () => {
  const strategy = selectReplicationPanelStrategy('mariadb')
  assert.deepEqual(strategy.mapGtid([
    ['gtid_slave_pos', '1-2-30'], ['gtid_binlog_pos', '1-2-31'],
    ['gtid_current_pos', '1-2-31'], ['gtid_slave_pos', '1-2-32'], [null, null],
  ]), { slavePos: '1-2-32', binlogPos: '1-2-31', currentPos: '1-2-31' })
})

test('MariaDB channel mapping preserves uppercase lookup, missing-column defaults, and lag conversion', () => {
  const strategy = selectReplicationPanelStrategy('mariadb')
  const columns = [
    'connection_name', 'master_host', 'master_port', 'slave_io_running', 'slave_sql_running',
    'seconds_behind_master', 'master_log_file', 'read_master_log_pos', 'last_error',
  ]
  assert.deepEqual(strategy.mapChannels(columns, [
    ['channel_a', 'db.local', '3306', 'Yes', 'Yes', '12', 'bin.000007', '128', ''],
    [null, null, null, null, null, null, null, null, null],
  ]), [
    { connectionName: 'channel_a', masterHost: 'db.local', masterPort: '3306', ioRunning: 'Yes', sqlRunning: 'Yes', lagSecs: 12, masterLogFile: 'bin.000007', readMasterLogPos: '128', lastError: '' },
    { connectionName: '', masterHost: '', masterPort: '', ioRunning: '', sqlRunning: '', lagSecs: null, masterLogFile: '', readMasterLogPos: '', lastError: '' },
  ])
  assert.deepEqual(strategy.mapChannels([], [[null]]), [
    { connectionName: '', masterHost: '', masterPort: '', ioRunning: '', sqlRunning: '', lagSecs: null, masterLogFile: '', readMasterLogPos: '', lastError: '' },
  ])
})
