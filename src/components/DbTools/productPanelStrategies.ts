import type { ConnType } from '../../types'

export interface ProductQueryResult {
  columns: string[]
  rows: (string | null)[][]
}

export type ProductQuery = (sql: string) => Promise<ProductQueryResult>

const text = (value: string | null | undefined, fallback = '') => String(value ?? fallback)
const integer = (value: string | null | undefined) => parseInt(text(value, '0'), 10)

export interface TidbPanelStrategy {
  id: 'tidb'
  versionSql: string
  clusterSql: string
  hotspotSql: string
  tikvSql: string
  variablesSql: string
  txnModeSql: string
  safePointSql: string
  ddlJobsSql: string
  version(raw: string): string
  cluster(rows: (string | null)[][]): { type: string; instance: string; statusAddress: string; version: string; startTime: string; uptime: string; serverID: string }[]
  hotspots(rows: (string | null)[][]): { tableId: number; indexId: number; dbName: string; tableName: string; indexName: string; regionId: number; maxHotDegree: number; regionCount: number; flowBytes: string; hotRegionType: string }[]
  stores(rows: (string | null)[][]): { storeId: number; address: string; state: string; leaderCount: number; regionCount: number; capacity: string; available: string; usedPct: string }[]
  txnInfo(vars: Record<string, string>, txnMode: string, safePoint: string): { safePoint: string; gcLifeTime: string; txnMode: string; largeClientTx: string }
  ddlJobs(rows: (string | null)[][]): { jobId: number; dbName: string; tableName: string; jobType: string; state: string; startTime: string; elapsed: string; progress: string }[]
}

const TIDB: TidbPanelStrategy = {
  id: 'tidb',
  versionSql: 'SELECT tidb_version()',
  clusterSql: `SELECT TYPE, INSTANCE, STATUS_ADDRESS, VERSION,
        START_TIME, UPTIME, SERVER_ID
      FROM INFORMATION_SCHEMA.CLUSTER_INFO
      ORDER BY TYPE, INSTANCE`,
  hotspotSql: `SELECT
        TABLE_ID, INDEX_ID,
        DB_NAME, TABLE_NAME, INDEX_NAME,
        REGION_ID, MAX_HOT_DEGREE, REGION_COUNT,
        FLOW_BYTES, TYPE
      FROM INFORMATION_SCHEMA.TIDB_HOT_REGIONS
      ORDER BY MAX_HOT_DEGREE DESC
      LIMIT 30`,
  tikvSql: `SELECT
        STORE_ID, ADDRESS, STORE_STATE_NAME,
        LEADER_COUNT, REGION_COUNT, CAPACITY, AVAILABLE
      FROM INFORMATION_SCHEMA.TIKV_STORE_STATUS
      ORDER BY STORE_ID`,
  variablesSql: "SHOW VARIABLES LIKE 'tidb_%gc%'",
  txnModeSql: 'SELECT @@tidb_txn_mode',
  safePointSql: "SELECT variable_value FROM mysql.tidb WHERE variable_name = 'tikv_gc_safe_point'",
  ddlJobsSql: 'ADMIN SHOW DDL JOBS 20',
  version(raw) {
    const match = raw.match(/Release Version: ([\d.\-a-zA-Z]+)/)
    return match?.[1] ?? raw.slice(0, 40)
  },
  cluster(rows) {
    return rows.map(r => ({
      type: text(r[0]), instance: text(r[1]), statusAddress: text(r[2]),
      version: text(r[3]).slice(0, 20), startTime: text(r[4]).slice(0, 19),
      uptime: text(r[5]), serverID: text(r[6]),
    }))
  },
  hotspots(rows) {
    return rows.map(r => ({
      tableId: integer(r[0]), indexId: integer(r[1]), dbName: text(r[2]), tableName: text(r[3]),
      indexName: text(r[4]), regionId: integer(r[5]), maxHotDegree: integer(r[6]),
      regionCount: integer(r[7]), flowBytes: text(r[8]), hotRegionType: text(r[9]),
    }))
  },
  stores(rows) {
    const toBytes = (value: string): number => {
      const match = value.trim().match(/^([\d.]+)\s*([KMGTP]?i?B)?$/i)
      if (!match) return NaN
      const unit = (match[2] || 'B').toUpperCase()
      const factors: Record<string, number> = {
        B: 1, KB: 1e3, MB: 1e6, GB: 1e9, TB: 1e12, PB: 1e15,
        KIB: 1024, MIB: 1024 ** 2, GIB: 1024 ** 3, TIB: 1024 ** 4, PIB: 1024 ** 5,
      }
      return parseFloat(match[1]) * (factors[unit] ?? 1)
    }
    return rows.map(r => {
      const capacity = text(r[5]), available = text(r[6])
      const capacityBytes = toBytes(capacity), availableBytes = toBytes(available)
      const percent = capacityBytes > 0 && !isNaN(availableBytes)
        ? ((capacityBytes - availableBytes) * 100 / capacityBytes).toFixed(1)
        : '—'
      return {
        storeId: integer(r[0]), address: text(r[1]), state: text(r[2]), leaderCount: integer(r[3]),
        regionCount: integer(r[4]), capacity, available, usedPct: percent + '%',
      }
    })
  },
  txnInfo(vars, txnMode, safePoint) {
    return {
      safePoint,
      gcLifeTime: vars['tidb_gc_life_time'] ?? vars['tikv_gc_life_time'] ?? '—',
      txnMode,
      largeClientTx: vars['tidb_allow_remove_auto_inc'] ?? '—',
    }
  },
  ddlJobs(rows) {
    return rows.map(r => ({
      jobId: integer(r[0]), dbName: text(r[1]), tableName: text(r[2]), jobType: text(r[3]),
      state: text(r[4]), startTime: text(r[7]).slice(0, 19), elapsed: text(r[8]), progress: text(r[10]),
    }))
  },
}

export function selectTidbPanelStrategy(connType: ConnType): TidbPanelStrategy | null {
  return connType === 'tidb' ? TIDB : null
}

export interface OceanBasePanelStrategy {
  id: 'oceanBase'
  versionSql: string
  fallbackVersionSql: string
  zoneSql: string
  tenantSql: string
  compactionSql: string
  topSqlSql: string
  mapServers(rows: (string | null)[][]): { svrIp: string; svrPort: number; zone: string; status: string; startServiceTime: string; cpuCapacity: string; memCapacity: string }[]
  mapTenants(rows: (string | null)[][]): { tenantId: number; tenantName: string; tenantType: string; primaryZone: string; status: string; cpuUsed: string; memUsed: string }[]
  mapCompaction(row: (string | null)[] | undefined): { frozen_scn: string; last_scn: string; is_error: string; is_suspended: string; start_time: string; finish_time: string; status: string } | null
  mapTopSql(rows: (string | null)[][]): { sqlId: string; elapsed: string; executions: string; avgElapsed: string; scanRows: string; userName: string; dbName: string; sqlText: string }[]
}

const OCEAN_BASE: OceanBasePanelStrategy = {
  id: 'oceanBase',
  versionSql: 'SELECT ob_version()',
  fallbackVersionSql: 'SELECT version()',
  zoneSql: `SELECT s.svr_ip, s.svr_port, s.zone, s.status,
        DATE_FORMAT(s.start_service_time, '%Y-%m-%d %H:%i') AS start_svc,
        g.cpu_capacity_max AS cpu_cap,
        g.mem_capacity AS mem_cap
      FROM oceanbase.DBA_OB_SERVERS s
      LEFT JOIN oceanbase.GV$OB_SERVERS g
        ON g.svr_ip = s.svr_ip AND g.svr_port = s.svr_port
      ORDER BY s.zone, s.svr_ip`,
  tenantSql: `SELECT t.tenant_id, t.tenant_name, t.tenant_type, t.primary_zone, t.status,
        u.max_cpu AS cpu_used,
        u.memory_size AS mem_used
      FROM oceanbase.DBA_OB_TENANTS t
      LEFT JOIN (
        SELECT tenant_id, SUM(max_cpu) AS max_cpu, SUM(memory_size) AS memory_size
        FROM oceanbase.DBA_OB_UNITS GROUP BY tenant_id
      ) u ON u.tenant_id = t.tenant_id
      ORDER BY t.tenant_id`,
  compactionSql: `SELECT
        frozen_scn, last_scn,
        is_error, is_suspended,
        DATE_FORMAT(start_time, '%Y-%m-%d %H:%i:%s') AS start_time,
        DATE_FORMAT(last_finish_time, '%Y-%m-%d %H:%i:%s') AS finish_time,
        status
      FROM oceanbase.DBA_OB_MAJOR_COMPACTION
      LIMIT 1`,
  topSqlSql: `SELECT
        SQL_ID,
        round(sum(ELAPSED_TIME)/1000) || 'ms' AS total_elapsed,
        COUNT(*) AS executions,
        round(avg(ELAPSED_TIME)/1000) || 'ms' AS avg_elapsed,
        sum(ROW_CACHE_HIT) AS scan_rows,
        USER_NAME, DB_NAME,
        left(QUERY_SQL, 100) AS sql_text
      FROM oceanbase.GV$OB_SQL_AUDIT
      WHERE REQUEST_TIME > UNIX_TIMESTAMP(DATE_SUB(NOW(), INTERVAL 30 MINUTE)) * 1000000
      GROUP BY SQL_ID, USER_NAME, DB_NAME, QUERY_SQL
      ORDER BY sum(ELAPSED_TIME) DESC
      LIMIT 20`,
  mapServers(rows) {
    return rows.map(r => ({ svrIp: text(r[0]), svrPort: integer(r[1]), zone: text(r[2]), status: text(r[3]), startServiceTime: text(r[4]), cpuCapacity: text(r[5]), memCapacity: text(r[6]) }))
  },
  mapTenants(rows) {
    return rows.map(r => ({ tenantId: integer(r[0]), tenantName: text(r[1]), tenantType: text(r[2]), primaryZone: text(r[3]), status: text(r[4]), cpuUsed: text(r[5], '—'), memUsed: text(r[6], '—') }))
  },
  mapCompaction(row) {
    if (!row) return null
    return { frozen_scn: text(row[0]), last_scn: text(row[1]), is_error: text(row[2], 'NO'), is_suspended: text(row[3], 'NO'), start_time: text(row[4]), finish_time: text(row[5], '—'), status: text(row[6]) }
  },
  mapTopSql(rows) {
    return rows.map(r => ({ sqlId: text(r[0]), elapsed: text(r[1]), executions: text(r[2]), avgElapsed: text(r[3]), scanRows: text(r[4]), userName: text(r[5]), dbName: text(r[6]), sqlText: text(r[7]) }))
  },
}

export function selectOceanBasePanelStrategy(connType: ConnType): OceanBasePanelStrategy | null {
  return connType === 'oceanBase' ? OCEAN_BASE : null
}

export interface ClickHousePanelStrategy {
  id: 'clickHouse'
  partsSql: string
  mergesSql: string
  mutationsSql: string
  clustersSql: string
  replicasSql: string
  slowQueriesSql: string
  processesSql: string
  killQuerySql(queryId: string): string
  mapParts(rows: string[][]): { db: string; table: string; partition: string; partsCount: number; rowsTotal: string; compressedBytes: string; uncompressedBytes: string; compressionRatio: string; isActive: boolean }[]
  mapMerges(rows: string[][]): { db: string; table: string; elapsed: string; progress: string; rowsRead: string; rowsWritten: string; numParts: number }[]
  mapMutations(rows: string[][]): { db: string; table: string; mutationId: string; command: string; isDone: boolean; partsToMutate: number; partsDone: number; failReason: string; createTime: string }[]
  mapClusters(rows: string[][]): { clusterName: string; shard: number; shardWeight: number; replica: number; hostName: string; hostAddress: string; port: number; isLocal: boolean; user: string }[]
  mapReplicas(rows: string[][]): { db: string; table: string; engine: string; isLeader: boolean; isReadonly: boolean; absoluteDelay: number; queueSize: number; insertsInQueue: number; mergesInQueue: number }[]
  mapSlowQueries(rows: string[][]): { queryId: string; user: string; elapsed: string; readRows: string; readBytes: string; memoryUsage: string; queryNormalized: string }[]
  mapProcesses(rows: string[][]): { queryId: string; user: string; elapsed: string; readRows: string; memoryUsage: string; query: string }[]
}

const CLICKHOUSE: ClickHousePanelStrategy = {
  id: 'clickHouse',
  partsSql: `SELECT database, table, partition,
          countIf(active) AS parts_count,
          formatReadableQuantity(sumIf(rows, active)) AS rows_total,
          formatReadableSize(sumIf(bytes_on_disk, active)) AS compressed,
          formatReadableSize(sumIf(data_uncompressed_bytes, active)) AS uncompressed,
          if(sumIf(data_uncompressed_bytes, active) > 0,
            toString(round(sumIf(bytes_on_disk, active) / sumIf(data_uncompressed_bytes, active), 3)),
            '0') AS ratio,
          1 AS is_active
        FROM system.parts
        WHERE database NOT IN ('system')
        GROUP BY database, table, partition
        ORDER BY sumIf(bytes_on_disk, active) DESC
        LIMIT 200`,
  mergesSql: `SELECT database, table, elapsed, progress,
          formatReadableQuantity(rows_read) AS rows_read,
          formatReadableQuantity(rows_written) AS rows_written,
          num_parts
        FROM system.merges
        ORDER BY elapsed DESC
        LIMIT 50`,
  mutationsSql: `SELECT database, table, mutation_id, command,
          is_done, parts_to_do, parts_done,
          latest_fail_reason, toString(create_time) AS create_time
        FROM system.mutations
        ORDER BY create_time DESC
        LIMIT 100`,
  clustersSql: `SELECT cluster, shard_num, shard_weight, replica_num,
          host_name, host_address, port, is_local, user
        FROM system.clusters
        ORDER BY cluster, shard_num, replica_num`,
  replicasSql: `SELECT database, table, engine, is_leader, is_readonly,
          absolute_delay, queue_size, inserts_in_queue, merges_in_queue
        FROM system.replicas
        ORDER BY absolute_delay DESC
        LIMIT 100`,
  slowQueriesSql: `SELECT query_id, user,
          toString(round(query_duration_ms / 1000, 2)) AS elapsed_sec,
          formatReadableQuantity(read_rows) AS read_rows,
          formatReadableSize(read_bytes) AS read_bytes,
          formatReadableSize(memory_usage) AS memory_usage,
          query
        FROM system.query_log
        WHERE type = 'QueryFinish'
          AND query_duration_ms > 1000
          AND event_time >= now() - 3600
        ORDER BY query_duration_ms DESC
        LIMIT 50`,
  processesSql: `SELECT query_id, user,
          toString(round(elapsed, 2)) AS elapsed_sec,
          formatReadableQuantity(read_rows) AS read_rows,
          formatReadableSize(memory_usage) AS memory_usage,
          query
        FROM system.processes
        ORDER BY elapsed DESC`,
  killQuerySql(queryId) { return `KILL QUERY WHERE query_id = '${queryId.replace(/'/g, "''")}'` },
  mapParts(rows) { return rows.map(r => ({ db: r[0], table: r[1], partition: r[2], partsCount: Number(r[3]), rowsTotal: r[4], compressedBytes: r[5], uncompressedBytes: r[6], compressionRatio: r[7], isActive: true })) },
  mapMerges(rows) { return rows.map(r => ({ db: r[0], table: r[1], elapsed: r[2], progress: r[3], rowsRead: r[4], rowsWritten: r[5], numParts: Number(r[6]) })) },
  mapMutations(rows) { return rows.map(r => ({ db: r[0], table: r[1], mutationId: r[2], command: r[3], isDone: r[4] === '1', partsToMutate: Number(r[5]), partsDone: Number(r[6]), failReason: r[7], createTime: r[8] })) },
  mapClusters(rows) { return rows.map(r => ({ clusterName: r[0], shard: Number(r[1]), shardWeight: Number(r[2]), replica: Number(r[3]), hostName: r[4], hostAddress: r[5], port: Number(r[6]), isLocal: r[7] === '1', user: r[8] })) },
  mapReplicas(rows) { return rows.map(r => ({ db: r[0], table: r[1], engine: r[2], isLeader: r[3] === '1', isReadonly: r[4] === '1', absoluteDelay: Number(r[5]), queueSize: Number(r[6]), insertsInQueue: Number(r[7]), mergesInQueue: Number(r[8]) })) },
  mapSlowQueries(rows) { return rows.map(r => ({ queryId: r[0], user: r[1], elapsed: r[2] + 's', readRows: r[3], readBytes: r[4], memoryUsage: r[5], queryNormalized: r[6] })) },
  mapProcesses(rows) { return rows.map(r => ({ queryId: r[0], user: r[1], elapsed: r[2] + 's', readRows: r[3], memoryUsage: r[4], query: r[5] })) },
}

export function selectClickHousePanelStrategy(connType: ConnType): ClickHousePanelStrategy | null {
  return connType === 'clickHouse' ? CLICKHOUSE : null
}

export interface ChLineagePanelStrategy {
  id: 'clickHouse'
  parseLineage(value: unknown): { nodes: LineageNode[]; edges: LineageEdge[] }
}

export interface LineageNode { id: string; database: string; name: string; engine: string; isMv: boolean }
export interface LineageEdge { from: string; to: string }

const CH_LINEAGE: ChLineagePanelStrategy = {
  id: 'clickHouse',
  parseLineage(value) {
    return value as { nodes: LineageNode[]; edges: LineageEdge[] }
  },
}

export function selectChLineagePanelStrategy(connType: ConnType): ChLineagePanelStrategy | null {
  return connType === 'clickHouse' ? CH_LINEAGE : null
}

export interface OgDbePerfPanelStrategy {
  id: 'openGauss'
  availabilitySql: string
  topSqlSql: string
  waitsSql: string
  memorySql: string
  instanceSql: string
  mapTopSql(rows: (string | null)[][]): { sqlId: string; calls: number; totalElapsed: string; avgElapsed: string; rows: number; sqlText: string; userName: string }[]
  mapWaits(rows: (string | null)[][]): { waitStatus: string; waitCount: number; nodeName: string; threadName: string }[]
  mapMemory(rows: (string | null)[][]): { ctxName: string; totalSize: string; freeSize: string; usedPct: string }[]
  mapInstance(rows: (string | null)[][]): Record<string, string>
}

const OG_DBE_PERF: OgDbePerfPanelStrategy = {
  id: 'openGauss',
  availabilitySql: 'SELECT 1 FROM dbe_perf.statement LIMIT 0',
  topSqlSql: `SELECT
        unique_sql_id::text AS sql_id,
        n_calls AS calls,
        n_tuples_returned AS rows,
        round(total_elapse_time / 1000) || 'ms' AS total_elapsed,
        CASE WHEN n_calls > 0 THEN round(total_elapse_time / n_calls / 1000) || 'ms' ELSE '0ms' END AS avg_elapsed,
        left(query, 100) AS sql_text,
        user_name
      FROM dbe_perf.statement
      ORDER BY total_elapse_time DESC
      LIMIT 30`,
  waitsSql: `SELECT
        wait_status,
        count(*) AS wait_count,
        node_name,
        thread_name
      FROM dbe_perf.wait_events
      GROUP BY wait_status, node_name, thread_name
      ORDER BY wait_count DESC
      LIMIT 30`,
  memorySql: `SELECT
        context_name,
        pg_size_pretty(total_size) AS total_size,
        pg_size_pretty(free_size)  AS free_size,
        CASE WHEN total_size > 0
          THEN round((total_size - free_size)::numeric * 100 / total_size, 1)::text || '%'
          ELSE '—' END AS used_pct
      FROM dbe_perf.memory_node_detail
      ORDER BY total_size DESC
      LIMIT 20`,
  instanceSql: `SELECT
        stat_name, value
      FROM dbe_perf.instance_time
      ORDER BY stat_name`,
  mapTopSql(rows) {
    return rows.map(r => ({ sqlId: text(r[0]), calls: integer(r[1]), rows: integer(r[2]), totalElapsed: text(r[3]), avgElapsed: text(r[4]), sqlText: text(r[5]), userName: text(r[6]) }))
  },
  mapWaits(rows) {
    return rows.map(r => ({ waitStatus: text(r[0]), waitCount: integer(r[1]), nodeName: text(r[2]), threadName: text(r[3]) }))
  },
  mapMemory(rows) {
    return rows.map(r => ({ ctxName: text(r[0]), totalSize: text(r[1]), freeSize: text(r[2]), usedPct: text(r[3]) }))
  },
  mapInstance(rows) {
    const stats: Record<string, string> = {}
    for (const row of rows) stats[text(row[0])] = text(row[1])
    return stats
  },
}

export function selectOgDbePerfPanelStrategy(connType: ConnType): OgDbePerfPanelStrategy | null {
  return connType === 'openGauss' ? OG_DBE_PERF : null
}

export interface OgSecurityPanelStrategy {
  id: 'openGauss'
  auditEnabledSql: string
  auditPoliciesSql: string
  maskPoliciesSql: string
  maskActionsSql: string
  encryptTablesSql: string
  mapAuditEnabled(rows: (string | null)[][]): boolean
  mapAuditPolicies(rows: (string | null)[][]): { policyName: string; policyType: string; enabled: string; comments: string }[]
  mapMaskPolicies(rows: (string | null)[][]): { policyName: string; enabled: string; filterClause: string; comments: string }[]
  mapMaskActions(rows: (string | null)[][]): { policyName: string; schemaName: string; tableName: string; columnName: string; maskFunction: string }[]
  mapEncryptTables(rows: (string | null)[][]): string[]
}

const OG_SECURITY: OgSecurityPanelStrategy = {
  id: 'openGauss',
  auditEnabledSql: "SELECT setting FROM pg_settings WHERE name = 'enable_security_policy'",
  auditPoliciesSql: `SELECT
          polname AS policy_name,
          CASE poltype WHEN 'a' THEN 'ACCESS' WHEN 'p' THEN 'PRIVILEGE' ELSE poltype::text END AS policy_type,
          CASE polenabled WHEN true THEN '启用' ELSE '禁用' END AS enabled,
          COALESCE(polcomments, '') AS comments
        FROM gs_auditing_policy
        ORDER BY polname`,
  maskPoliciesSql: `SELECT
          polname AS policy_name,
          CASE polenabled WHEN true THEN '启用' ELSE '禁用' END AS enabled,
          COALESCE(polfilter::text, '') AS filter_clause,
          COALESCE(polcomments, '') AS comments
        FROM gs_masking_policy
        ORDER BY polname`,
  maskActionsSql: `SELECT
          p.polname AS policy_name,
          n.nspname AS schema_name,
          c.relname AS table_name,
          a.attname AS column_name,
          ma.actfunc AS mask_function
        FROM gs_masking_policy_actions ma
        JOIN gs_masking_policy p ON p.oid = ma.policyoid
        JOIN pg_attribute a ON a.attnum = ma.actcolumn
        JOIN pg_class c ON c.oid = a.attrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        ORDER BY p.polname, n.nspname, c.relname, a.attname`,
  encryptTablesSql: `SELECT
          n.nspname || '.' || c.relname AS table_fqn
        FROM pg_attribute a
        JOIN pg_class c ON c.oid = a.attrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE a.attkvtype IS NOT NULL AND a.attkvtype != 0
          AND n.nspname NOT IN ('pg_catalog','information_schema','sys')
        GROUP BY n.nspname, c.relname
        ORDER BY n.nspname, c.relname`,
  mapAuditEnabled(rows) { return (rows[0]?.[0] ?? 'off') === 'on' },
  mapAuditPolicies(rows) { return rows.map(r => ({ policyName: text(r[0]), policyType: text(r[1]), enabled: text(r[2]), comments: text(r[3]) })) },
  mapMaskPolicies(rows) { return rows.map(r => ({ policyName: text(r[0]), enabled: text(r[1]), filterClause: text(r[2]), comments: text(r[3]) })) },
  mapMaskActions(rows) { return rows.map(r => ({ policyName: text(r[0]), schemaName: text(r[1]), tableName: text(r[2]), columnName: text(r[3]), maskFunction: text(r[4]) })) },
  mapEncryptTables(rows) { return rows.map(r => text(r[0])) },
}

export function selectOgSecurityPanelStrategy(connType: ConnType): OgSecurityPanelStrategy | null {
  return connType === 'openGauss' ? OG_SECURITY : null
}

export interface OgIndexAdvisePanelStrategy {
  id: 'openGauss'
  buildSql(query: string): string
  mapResult(columns: string[], rows: (string | null)[][]): { schema: string; table: string; column: string }[]
}

const OG_INDEX_ADVISE: OgIndexAdvisePanelStrategy = {
  id: 'openGauss',
  buildSql(query) { return `SELECT * FROM gs_index_advise('${query.replace(/'/g, "''")}')` },
  mapResult(columns, rows) {
    const schemaIndex = columns.findIndex(c => c.toLowerCase() === 'schema')
    const tableIndex = columns.findIndex(c => c.toLowerCase() === 'table')
    const columnIndex = columns.findIndex(c => c.toLowerCase() === 'column')
    return rows.map(r => ({
      schema: text(r[schemaIndex >= 0 ? schemaIndex : 0]),
      table: text(r[tableIndex >= 0 ? tableIndex : 1]),
      column: text(r[columnIndex >= 0 ? columnIndex : 2]),
    }))
  },
}

export function selectOgIndexAdvisePanelStrategy(connType: ConnType): OgIndexAdvisePanelStrategy | null {
  return connType === 'openGauss' ? OG_INDEX_ADVISE : null
}

export interface KbMonitorPanelStrategy {
  id: 'kingBase'
  versionSql: string
  compatModeSql: string
  encodingSql: string
  maxConnectionsSql: string
  currentConnectionsSql: string
  databaseSizeSql: [string, string]
  uptimeSql: string
  licenseSql: string
  databaseStatsSql: [string, string]
  sessionsSql: [string, string]
  mapOverview(version: string, compatValue: string, encoding: string, maxConns: string, currentConns: string, dbSize: string, uptime: string, licenseInfo: string): { versionStr: string; compatMode: string; encoding: string; maxConns: number; currentConns: number; dbSize: string; uptime: string; licenseInfo: string }
  mapDbStats(rows: (string | null)[][]): { datname: string; numBackends: number; xactCommit: number; xactRollback: number; blksRead: number; blksHit: number; hitRate: string; deadlocks: number; tempFiles: number }[]
  mapSessions(rows: (string | null)[][]): { pid: number; usename: string; application: string; state: string; waitEvent: string; duration: string; query: string }[]
}

const KB_MONITOR: KbMonitorPanelStrategy = {
  id: 'kingBase',
  versionSql: 'SELECT version()',
  compatModeSql: 'SHOW enable_oracle_compatible_syntax',
  encodingSql: 'SELECT pg_encoding_to_char(encoding) FROM pg_database WHERE datname = current_database()',
  maxConnectionsSql: "SELECT setting::int FROM pg_settings WHERE name = 'max_connections'",
  currentConnectionsSql: 'SELECT count(*) FROM pg_stat_activity WHERE state IS NOT NULL',
  databaseSizeSql: [
    'SELECT sys_size_pretty(sys_database_size(current_database()))',
    'SELECT pg_size_pretty(pg_database_size(current_database()))',
  ],
  uptimeSql: 'SELECT now() - pg_postmaster_start_time()',
  licenseSql: 'SELECT * FROM sys_license LIMIT 1',
  databaseStatsSql: [
    `SELECT datname,
          numbackends,
          xact_commit,
          xact_rollback,
          blks_read,
          blks_hit,
          CASE WHEN (blks_read + blks_hit) > 0
            THEN round(blks_hit::numeric * 100 / (blks_read + blks_hit), 2)::text || '%'
            ELSE '—' END AS hit_rate,
          deadlocks,
          temp_files
         FROM sys_stat_database
         WHERE datname NOT IN ('template0','template1')
         ORDER BY xact_commit DESC
         LIMIT 20`,
    `SELECT datname,
          numbackends,
          xact_commit,
          xact_rollback,
          blks_read,
          blks_hit,
          CASE WHEN (blks_read + blks_hit) > 0
            THEN round(blks_hit::numeric * 100 / (blks_read + blks_hit), 2)::text || '%'
            ELSE '—' END AS hit_rate,
          deadlocks,
          temp_files
         FROM pg_stat_database
         WHERE datname NOT IN ('template0','template1')
         ORDER BY xact_commit DESC
         LIMIT 20`,
  ],
  sessionsSql: [
    `SELECT pid, usename,
          COALESCE(application_name, '') AS application,
          COALESCE(state, '?') AS state,
          COALESCE(wait_event_type || ':' || wait_event, '') AS wait_event,
          COALESCE(extract(epoch from (now() - query_start))::int::text || 's', '') AS duration,
          LEFT(COALESCE(query,''), 80) AS query
         FROM sys_stat_activity
         WHERE state IS NOT NULL
         ORDER BY query_start DESC NULLS LAST
         LIMIT 50`,
    `SELECT pid, usename,
          COALESCE(application_name, '') AS application,
          COALESCE(state, '?') AS state,
          COALESCE(wait_event_type || ':' || wait_event, '') AS wait_event,
          COALESCE(extract(epoch from (now() - query_start))::int::text || 's', '') AS duration,
          LEFT(COALESCE(query,''), 80) AS query
         FROM pg_stat_activity
         WHERE state IS NOT NULL
         ORDER BY query_start DESC NULLS LAST
         LIMIT 50`,
  ],
  mapOverview(version, compatValue, encoding, maxConns, currentConns, dbSize, uptime, licenseInfo) {
    const rawUptime = uptime.split('.')[0] ?? uptime
    return {
      versionStr: version,
      compatMode: compatValue === 'on' || compatValue === 'true' ? 'Oracle 兼容模式' : 'PostgreSQL 原生模式',
      encoding, maxConns: parseInt(maxConns, 10), currentConns: parseInt(currentConns, 10),
      dbSize, uptime: rawUptime, licenseInfo,
    }
  },
  mapDbStats(rows) {
    return rows.map(r => ({ datname: text(r[0]), numBackends: integer(r[1]), xactCommit: integer(r[2]), xactRollback: integer(r[3]), blksRead: integer(r[4]), blksHit: integer(r[5]), hitRate: text(r[6], '—'), deadlocks: integer(r[7]), tempFiles: integer(r[8]) }))
  },
  mapSessions(rows) {
    return rows.map(r => ({ pid: integer(r[0]), usename: text(r[1]), application: text(r[2]), state: text(r[3]), waitEvent: text(r[4]), duration: text(r[5]), query: text(r[6]) }))
  },
}

export function selectKbMonitorPanelStrategy(connType: ConnType): KbMonitorPanelStrategy | null {
  return connType === 'kingBase' ? KB_MONITOR : null
}

export interface KbAuditPanelStrategy {
  id: 'kingBase'
  auditKeys: { key: string; desc: string }[]
  reloadSql: string
  guideSteps: { title: string; code: string }[]
  extensionSql: string
  preloadSql: string
  configSql(key: string): string
  logsSql: string
  mapLogs(rows: (string | null)[][]): { logTime: string; userName: string; dbName: string; commandTag: string; objectType: string; objectName: string; statement: string; auditType: string }[]
  missingLogViewMessage: string
}

const KB_AUDIT: KbAuditPanelStrategy = {
  id: 'kingBase',
  auditKeys: [
    { key: 'pgaudit.log', desc: '记录的语句类型（read/write/function/role/ddl/misc/all）' },
    { key: 'pgaudit.log_catalog', desc: '是否记录系统表访问' },
    { key: 'pgaudit.log_client', desc: '是否同时输出到客户端' },
    { key: 'pgaudit.log_level', desc: '日志级别（log/warning/notice）' },
    { key: 'pgaudit.log_parameter', desc: '是否记录绑定参数' },
    { key: 'pgaudit.log_relation', desc: '是否为 SELECT/DML 每个对象单独输出' },
    { key: 'pgaudit.log_rows', desc: '是否记录影响行数' },
    { key: 'pgaudit.log_statement_once', desc: '子语句是否只输出一次主语句' },
    { key: 'pgaudit.role', desc: '用于对象级审计的主角色' },
  ],
  reloadSql: 'SELECT pg_reload_conf();',
  guideSteps: [
    {
      title: '第一步：修改 postgresql.conf',
      code: `# postgresql.conf（需要超级用户或直接编辑文件）
shared_preload_libraries = 'pgaudit'   # 加入已有列表，不要覆盖
pgaudit.log = 'write, ddl'             # 建议先从 ddl/write 开始，all 日志量极大
pgaudit.log_relation = on              # 记录每个对象
pgaudit.log_parameter = off            # 正式环境谨慎，可能包含敏感参数`,
    },
    {
      title: '第二步：重启数据库并安装扩展',
      code: `-- 重启实例后：
CREATE EXTENSION IF NOT EXISTS pgaudit;

-- 验证
SELECT * FROM pg_available_extensions WHERE name = 'pgaudit';
SHOW pgaudit.log;`,
    },
    {
      title: '第三步：配置三权分立角色（金仓推荐）',
      code: `-- 创建安全管理员和审计管理员
CREATE ROLE security_admin LOGIN PASSWORD '***' CREATEROLE;
CREATE ROLE audit_admin    LOGIN PASSWORD '***';

-- 将 pgaudit 角色分配给审计管理员（对象级审计）
ALTER SYSTEM SET pgaudit.role = 'audit_admin';
SELECT pg_reload_conf();

-- 审计管理员查询日志：通过日志文件或 pgaudit.log_view（如有）`,
    },
    {
      title: '查看审计日志',
      code: `-- 审计日志通常在 PostgreSQL 日志文件中（log_directory 配置路径）
-- 使用 pg_read_file 查看（需超级用户）：
SELECT pg_read_file('log/postgresql.log', 0, 1000000);

-- 或配置 log_destination = 'csvlog' 后从 CSV 格式读取`,
    },
  ],
  extensionSql: "SELECT installed_version FROM pg_available_extensions WHERE name = 'pgaudit'",
  preloadSql: "SELECT setting FROM pg_settings WHERE name = 'shared_preload_libraries'",
  configSql(key) { return `SELECT setting FROM pg_settings WHERE name = '${key}'` },
  logsSql: `SELECT
            log_time::text,
            user_name,
            database_name,
            command_tag,
            object_type,
            object_name,
            LEFT(statement, 120) AS statement,
            audit_type
          FROM pgaudit.log_view
          ORDER BY log_time DESC
          LIMIT 100`,
  mapLogs(rows) {
    return rows.map(r => ({ logTime: text(r[0]), userName: text(r[1]), dbName: text(r[2]), commandTag: text(r[3]), objectType: text(r[4]), objectName: text(r[5]), statement: text(r[6]), auditType: text(r[7]) }))
  },
  missingLogViewMessage: '该实例未提供 pgaudit.log_view 视图。审计日志通常写入 PostgreSQL 日志文件，请联系 DBA 查看服务器日志。',
}

export function selectKbAuditPanelStrategy(connType: ConnType): KbAuditPanelStrategy | null {
  return connType === 'kingBase' ? KB_AUDIT : null
}
