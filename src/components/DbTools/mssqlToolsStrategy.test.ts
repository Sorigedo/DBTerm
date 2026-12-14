import test from 'node:test'
import assert from 'node:assert/strict'
import { selectMssqlToolsStrategy } from './mssqlToolsStrategy.ts'

const fragmentSql = `SELECT s.name AS schema_name, t.name AS table_name, i.name AS index_name,
  CAST(ips.avg_fragmentation_in_percent AS DECIMAL(5,1)) AS frag_pct, ips.page_count
FROM sys.dm_db_index_physical_stats(DB_ID(), NULL, NULL, NULL, 'LIMITED') ips
JOIN sys.tables t ON t.object_id = ips.object_id
JOIN sys.schemas s ON s.schema_id = t.schema_id
JOIN sys.indexes i ON i.object_id = ips.object_id AND i.index_id = ips.index_id
WHERE ips.avg_fragmentation_in_percent > 5 AND ips.page_count > 100 AND i.name IS NOT NULL
ORDER BY ips.avg_fragmentation_in_percent DESC`

const agentJobsSql = `SELECT j.name AS job_name,
  CASE WHEN j.enabled = 1 THEN '启用' ELSE '禁用' END AS status,
  c.name AS category,
  (SELECT TOP 1 CASE h.run_status WHEN 1 THEN '成功' WHEN 0 THEN '失败' WHEN 3 THEN '取消' ELSE '其他' END
     FROM msdb.dbo.sysjobhistory h WHERE h.job_id = j.job_id AND h.step_id = 0 ORDER BY h.run_date DESC, h.run_time DESC) AS last_result,
  (SELECT TOP 1 CONVERT(VARCHAR, msdb.dbo.agent_datetime(h.run_date, h.run_time), 120)
     FROM msdb.dbo.sysjobhistory h WHERE h.job_id = j.job_id AND h.step_id = 0 ORDER BY h.run_date DESC, h.run_time DESC) AS last_run
FROM msdb.dbo.sysjobs j
LEFT JOIN msdb.dbo.syscategories c ON c.category_id = j.category_id
ORDER BY j.name`

const waitStatsSql = `SELECT TOP 30 wait_type,
  waiting_tasks_count,
  wait_time_ms,
  signal_wait_time_ms,
  (wait_time_ms - signal_wait_time_ms) AS resource_wait_ms,
  CAST(100.0 * wait_time_ms / NULLIF(SUM(wait_time_ms) OVER (), 0) AS DECIMAL(5,1)) AS pct
FROM sys.dm_os_wait_stats
WHERE wait_time_ms > 0 AND wait_type NOT IN (
  'CLR_SEMAPHORE','LAZYWRITER_SLEEP','RESOURCE_QUEUE','SLEEP_TASK','SLEEP_SYSTEMTASK',
  'SQLTRACE_BUFFER_FLUSH','WAITFOR','LOGMGR_QUEUE','CHECKPOINT_QUEUE','REQUEST_FOR_DEADLOCK_SEARCH',
  'XE_TIMER_EVENT','BROKER_TO_FLUSH','BROKER_TASK_STOP','CLR_MANUAL_EVENT','CLR_AUTO_EVENT',
  'DISPATCHER_QUEUE_SEMAPHORE','FT_IFTS_SCHEDULER_IDLE_WAIT','XE_DISPATCHER_WAIT','XE_DISPATCHER_JOIN',
  'SQLTRACE_INCREMENTAL_FLUSH_SLEEP','ONDEMAND_TASK_QUEUE','BROKER_EVENTHANDLER','SLEEP_BPOOL_FLUSH',
  'DIRTY_PAGE_POLL','HADR_FILESTREAM_IOMGR_IOCOMPLETION','SP_SERVER_DIAGNOSTICS_SLEEP'
)
ORDER BY wait_time_ms DESC`

const backupSql = `SELECT TOP 50 bs.database_name,
  CASE bs.type WHEN 'D' THEN '完整' WHEN 'I' THEN '差异' WHEN 'L' THEN '日志' WHEN 'F' THEN '文件' ELSE bs.type END AS type,
  CONVERT(VARCHAR, bs.backup_start_date, 120) AS start_time,
  CONVERT(VARCHAR, bs.backup_finish_date, 120) AS finish_time,
  CAST(bs.backup_size / 1048576.0 AS DECIMAL(12,1)) AS size_mb,
  bmf.physical_device_name
FROM msdb.dbo.backupset bs
LEFT JOIN msdb.dbo.backupmediafamily bmf ON bmf.media_set_id = bs.media_set_id
ORDER BY bs.backup_start_date DESC`

const availabilityGroupsSql = `SELECT ag.name AS ag_name, ar.replica_server_name,
  rs.role_desc, rs.operational_state_desc, rs.synchronization_health_desc, rs.connected_state_desc
FROM sys.availability_groups ag
JOIN sys.availability_replicas ar ON ar.group_id = ag.group_id
JOIN sys.dm_hadr_availability_replica_states rs ON rs.replica_id = ar.replica_id
ORDER BY ag.name, ar.replica_server_name`

test('SQL Server tools strategy preserves the exact DMV and msdb query text', () => {
  const strategy = selectMssqlToolsStrategy('sqlServer')

  assert.deepEqual(strategy && {
    fragmentSql: strategy.fragmentSql,
    agentJobsSql: strategy.agentJobsSql,
    waitStatsSql: strategy.waitStatsSql,
    backupSql: strategy.backupSql,
    availabilityGroupsSql: strategy.availabilityGroupsSql,
  }, {
    fragmentSql,
    agentJobsSql,
    waitStatsSql,
    backupSql,
    availabilityGroupsSql,
  })
})

test('SQL Server index maintenance preserves the 30 percent threshold and statement format', () => {
  const strategy = selectMssqlToolsStrategy('sqlServer')
  assert.ok(strategy)

  assert.deepEqual(strategy.buildIndexMaintenanceSql('dbo', 'users', 'IX_users_email', 30), {
    operation: 'REBUILD',
    sql: 'ALTER INDEX [IX_users_email] ON [dbo].[users] REBUILD;',
  })
  assert.deepEqual(strategy.buildIndexMaintenanceSql('sales', 'orders', 'IX_orders_created', 29.9), {
    operation: 'REORGANIZE',
    sql: 'ALTER INDEX [IX_orders_created] ON [sales].[orders] REORGANIZE;',
  })
  assert.deepEqual(strategy.buildIndexMaintenanceSql('s', 't', 'i', Number.NaN), {
    operation: 'REORGANIZE',
    sql: 'ALTER INDEX [i] ON [s].[t] REORGANIZE;',
  })
  assert.deepEqual(strategy.buildIndexMaintenanceSql(null, null, null, 0), {
    operation: 'REORGANIZE',
    sql: 'ALTER INDEX [null] ON [null].[null] REORGANIZE;',
  })
})

test('SQL Server tools strategy is unavailable to other connection types', () => {
  for (const connType of ['mysql', 'postgres', 'mariadb', 'redis', 'mongodb', 'oracle']) {
    assert.equal(selectMssqlToolsStrategy(connType), null, connType)
  }
})
