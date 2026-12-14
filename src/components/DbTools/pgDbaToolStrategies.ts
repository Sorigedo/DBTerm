import type { ConnType } from '../../types'

type PanelQuery = { key: string; sql?: string; build?: (...args: string[]) => string }
interface QueryStrategy {
  queries: PanelQuery[]
  query(key: string, ...args: string[]): string
}

export interface PgVectorQueryArgs {
  schema: string
  table: string
  column: string
  vectorText: string
  dimensions: number | null
  operator: string
  topK: number
}

interface AdvancedStrategy extends QueryStrategy {
  mapExtensions(rows: (string | null)[][]): { name: string; defaultVersion: string; installedVersion: string | null; comment: string }[]
  mapMatViews(rows: (string | null)[][]): { schemaName: string; matViewName: string; isPopulated: boolean; lastRefresh: string | null; rowEstimate: number; sizeMb: number; hasUniqueIndex: boolean }[]
  mapTablespaces(rows: (string | null)[][]): { name: string; owner: string; location: string; sizeMb: number; optString: string }[]
  mapPolicies(rows: (string | null)[][]): { schemaName: string; tableName: string; rlsEnabled: boolean; policyName: string; roles: string; cmd: string; usingExpr: string; withCheckExpr: string }[]
  mapSequences(rows: (string | null)[][]): { schemaName: string; sequenceName: string; dataType: string; startValue: string; minValue: string; maxValue: string; increment: string; cycleOption: string; lastValue: string | null; nearExhaust: boolean }[]
  mapLargeObjects(rows: (string | null)[][]): { totalCount: number; totalSizeMb: number; ownedCount: number; orphanCount: number } | null
  mapToastTables(rows: (string | null)[][]): { schemaName: string; tableName: string; toastSizeMb: number; toastRelname: string }[]
  dropExtension(name: string): string
  createExtension(name: string): string
  refreshMatView(schema: string, name: string, concurrent: boolean): string
}

interface MaintenanceStrategy extends QueryStrategy {
  listTablesIpc: { command: string; args: (id: string, schema: string) => { id: string; schema: string } }
  repackInstallSql: string
  queries: PanelQuery[]
  mapNames(rows: (string | null)[][]): string[]
  vacuumTarget(schema: string | undefined, table: string): { target: string | null; previewTarget: string }
  vacuum(mode: string, verbose: boolean, target: string | null): string
  vacuumPreview(mode: string, verbose: boolean, schema: string | undefined, table: string): string
  reindex(target: string, schema: string | undefined, name: string, concurrently: boolean): string
  repackCommand(tool: string, host: string, port: string, user: string, database: string, table: string): string
  mapAutovac(rows: (string | null)[][]): { schemaName: string; tableName: string; nLiveTup: number; nDeadTup: number; deadPct: number; lastAutovacuum: string; lastAutoanalyze: string; vacuumCount: number }[]
  mapBloat(rows: (string | null)[][]): { schemaName: string; tableName: string; realSizeMb: number; extraSizeMb: number; extraPct: number; isIndex: boolean; bloatDesc: string }[]
  mapXid(rows: (string | null)[][]): { datname: string; age: number; maxFreezeAge: number; pct: number; risky: boolean }[]
  mapRepackTargets(rows: (string | null)[][]): { schema: string; table: string; totalMb: number; deadPct: number }[]
  mapDatabaseAndUser(row: (string | null)[] | undefined): { database: string; user: string }
}

interface PartitionStrategy extends QueryStrategy {
  mapTables(rows: (string | null)[][]): { schemaName: string; tableName: string; partStrategy: string; partKeyExpr: string; partCount: number }[]
  mapChildren(rows: (string | null)[][]): { schemaName: string; tableName: string; partBound: string; isSubPartitioned: boolean; rowEstimate: number; sizeMb: number; isLeaf: boolean }[]
  mapStrategy(value: string): string
  boundPlaceholder(value: string, create: boolean): string
  detach(schema: string, table: string, childSchema: string, childTable: string): string
  attach(schema: string, table: string, childTable: string, bound: string): string
  create(schema: string, table: string, childTable: string, bound: string): string
  attachPreview(schema: string, table: string, childTable: string, bound: string): string
  createPreview(schema: string, table: string, childTable: string, bound: string): string
}

interface RolesStrategy {
  listSql: string
  mapRoles(rows: (string | null)[][]): { name: string; superuser: boolean; canLogin: boolean; createRole: boolean; createDb: boolean; replication: boolean; bypassRls: boolean; connLimit: number; validUntil: string | null; memberOf: string[]; members: string[] }[]
  maskPassword(sql: string): string
  grant(role: string, target: string): string
  revoke(role: string, target: string): string
  previewCreate(name: string, password: string): string
  create(name: string, password: string): string
  drop(name: string): string
  password(target: string, password: string, masked?: boolean): string
}

interface VectorStrategy {
  operators: { value: string; label: string }[]
  infoIpc: { command: string; args: (id: string) => { id: string } }
  queryIpc(id: string, sql: string): { command: string; args: { id: string; sql: string } }
  buildQuery(args: PgVectorQueryArgs): { sql: string } | { error: string }
}

interface ReplicationStrategy extends QueryStrategy {
  mapPhysical(rows: (string | null)[][]): { pid: number; appName: string; clientAddr: string; state: string; sentLsn: string; writeLsn: string; flushLsn: string; replayLsn: string; writeLagMs: number; flushLagMs: number; replayLagMs: number; syncState: string }[]
  mapSlots(rows: (string | null)[][]): { slotName: string; plugin: string; slotType: string; database: string | null; active: boolean; restartLsn: string; confirmedFlushLsn: string; walStatus: string; safeWalSizeMb: number | null }[]
  mapSubscriptions(rows: (string | null)[][]): { subname: string; connectionInfo: string; slotName: string; publications: string; enabled: boolean; workerCount: number; receivedLsn: string; latestEndLsn: string; latestEndTime: string }[]
  mapWal(rows: (string | null)[][]): { name: string; value: string }[]
  mapSyncSettings(rows: (string | null)[][]): { syncStandbyNames: string; syncCommit: string; configuredNames: string[] }
  mapSyncReplicas(rows: (string | null)[][]): { connectedApps: string[]; syncReplicas: string[] }
  dropSlot(name: string): string
  mapPrimary(value: string | null | undefined): boolean
  walQuery(isPrimary: boolean | null): string
  mapSubscriptionsError(error: unknown): 'ignore' | 'show'
}

interface FdwStrategy extends QueryStrategy {
  examples: [string, string]
  mapWrappers(rows: (string | null)[][]): string[]
  mapServers(rows: (string | null)[][]): { name: string; fdwName: string; options: string; owner: string; userMappings: { mappedUser: string; options: string }[]; foreignTables: { schemaName: string; tableName: string; serverName: string; options: string }[] }[]
  mapUserMappings(rows: (string | null)[][], servers: ReturnType<FdwStrategy['mapServers']>): void
  mapForeignTables(rows: (string | null)[][], servers: ReturnType<FdwStrategy['mapServers']>): void
  maskOptions(options: string): string
}

interface PartmanStrategy extends QueryStrategy {
  installSql: string
  isInstalled(rows: (string | null)[][]): boolean
  mapPartitionCount(rows: (string | null)[][]): number
  maintenance(table: string): string
  nativeScript(table: string, interval: string, column: string): string
  mapConfigRows(rows: (string | null)[][], count: (parent: string) => Promise<number>): Promise<{
    parentTable: string; controlColumn: string; partitionType: string; partitionInterval: string; retention: string | null;
    retentionKeepTable: boolean; premake: number; automaticMaintenance: string; lastPartitionCreated: string;
    lastRunTime: string; totalPartitions: number
  }[]>
}

interface BouncerStrategy {
  commands: Record<'pools' | 'clients' | 'servers' | 'stats' | 'config', string>
  mapPoolMode(rows: (string | null)[][]): string
  mapPools(rows: (string | null)[][]): { database: string; user: string; clActive: number; clWaiting: number; svActive: number; svIdle: number; svUsed: number; svTested: number; svLogin: number; maxwait: number; poolMode: string }[]
  mapClients(rows: (string | null)[][]): { type: string; user: string; database: string; state: string; addr: string; port: string; localAddr: string; localPort: string; waitTime: number; age: number }[]
  mapServers(rows: (string | null)[][]): { type: string; user: string; database: string; state: string; addr: string; port: string; localAddr: string; localPort: string; linkPtr: string; age: number }[]
  mapStats(columns: string[], rows: (string | null)[][]): { database: string; totalRequests: number; totalReceived: number; totalSent: number; totalQueryTime: number; avgReqTime: number }[]
  mapConfig(rows: (string | null)[][]): { key: string; value: string; changeable: string }[]
}

export interface PgDbaToolStrategy {
  connType: ConnType
  panels: {
    advanced: AdvancedStrategy
    maintenance: MaintenanceStrategy
    partition: PartitionStrategy
    roles: RolesStrategy
    vector: VectorStrategy
    replication: ReplicationStrategy
    fdw: FdwStrategy
    partman: PartmanStrategy
    bouncer: BouncerStrategy
  }
}

function createQueryStrategy(queries: PanelQuery[]): QueryStrategy {
  return {
    queries,
    query(key, ...args) {
      const selected = queries.find(item => item.key === key)
      if (!selected) throw new Error(`未知 PG DBA 查询：${key}`)
      return selected.sql ?? selected.build?.(...args) ?? ''
    },
  }
}

const ADVANCED: AdvancedStrategy = {
  ...createQueryStrategy([
    { key: 'extensions', sql: `SELECT ae.name,
          COALESCE(ae.default_version, ''),
          ie.extversion AS installed_version,
          COALESCE(ae.comment, '')
        FROM pg_available_extensions ae
        LEFT JOIN pg_extension ie ON ie.extname = ae.name
        ORDER BY (ie.extversion IS NOT NULL) DESC, ae.name` },
    { key: 'matViews', sql: `SELECT mv.schemaname, mv.matviewname,
          mv.ispopulated,
          NULL::text AS last_refresh,
          mvc.reltuples::bigint,
          pg_total_relation_size(mvc.oid) / 1024 / 1024,
          EXISTS (
            SELECT 1 FROM pg_index pi
            WHERE pi.indrelid = mvc.oid AND pi.indisunique
          )
        FROM pg_matviews mv
        JOIN pg_namespace mvn ON mvn.nspname = mv.schemaname
        JOIN pg_class mvc ON mvc.relname = mv.matviewname AND mvc.relnamespace = mvn.oid
        ORDER BY mv.schemaname, mv.matviewname` },
    { key: 'tablespaces', sql: `SELECT spcname,
          pg_catalog.pg_get_userbyid(spcowner),
          COALESCE(pg_catalog.pg_tablespace_location(oid), '(默认)'),
          COALESCE(pg_tablespace_size(oid) / 1024 / 1024, 0)::bigint,
          COALESCE(spcoptions::text, '')
        FROM pg_tablespace
        ORDER BY spcname` },
    { key: 'rls', sql: `SELECT n.nspname, c.relname,
          c.relrowsecurity,
          COALESCE(p.polname, ''),
          COALESCE(array_to_string(p.polroles::regrole[], ', '), 'PUBLIC'),
          COALESCE(p.polcmd::text, ''),
          COALESCE(pg_catalog.pg_get_expr(p.polqual, p.polrelid), ''),
          COALESCE(pg_catalog.pg_get_expr(p.polwithcheck, p.polrelid), '')
        FROM pg_class c
        JOIN pg_namespace n ON n.oid = c.relnamespace
        LEFT JOIN pg_policy p ON p.polrelid = c.oid
        WHERE c.relkind = 'r' AND c.relrowsecurity = true
        ORDER BY n.nspname, c.relname, p.polname` },
    { key: 'sequences', sql: `SELECT sequence_schema, sequence_name,
          data_type,
          start_value::text, minimum_value::text, maximum_value::text,
          increment::text, cycle_option,
          NULL::text AS last_value
        FROM information_schema.sequences
        ORDER BY sequence_schema, sequence_name` },
    { key: 'largeObjects', sql: `SELECT
          count(DISTINCT loid)::bigint,
          COALESCE(sum(length(data))::bigint / 1024 / 1024, 0)::bigint,
          count(DISTINCT loid) FILTER (WHERE lomowner <> 0)::bigint,
          count(DISTINCT loid) FILTER (WHERE lomowner = 0)::bigint
        FROM pg_largeobject
        LEFT JOIN pg_largeobject_metadata ON pg_largeobject_metadata.oid = pg_largeobject.loid` },
    { key: 'toastTables', sql: `SELECT n.nspname, c.relname,
          pg_total_relation_size(t.oid) / 1024 / 1024,
          t.relname
        FROM pg_class c
        JOIN pg_namespace n ON n.oid = c.relnamespace
        JOIN pg_class t ON t.oid = c.reltoastrelid
        WHERE c.relkind = 'r' AND c.reltoastrelid <> 0
          AND pg_total_relation_size(t.oid) > 1024 * 1024
        ORDER BY pg_total_relation_size(t.oid) DESC
        LIMIT 30` },
  ]),
  mapExtensions: rows => rows.map(r => ({ name: String(r[0] ?? ''), defaultVersion: String(r[1] ?? ''), installedVersion: r[2] ? String(r[2]) : null, comment: String(r[3] ?? '') })),
  mapMatViews: rows => rows.map(r => ({ schemaName: String(r[0] ?? ''), matViewName: String(r[1] ?? ''), isPopulated: r[2] === 't' || r[2] === 'true' || r[2] === '1', lastRefresh: r[3] ? String(r[3]) : null, rowEstimate: Number(r[4] ?? 0), sizeMb: Number(r[5] ?? 0), hasUniqueIndex: r[6] === 't' || r[6] === 'true' || r[6] === '1' })),
  mapTablespaces: rows => rows.map(r => ({ name: String(r[0] ?? ''), owner: String(r[1] ?? ''), location: String(r[2] ?? ''), sizeMb: Number(r[3] ?? 0), optString: String(r[4] ?? '') })),
  mapPolicies: rows => rows.map(r => ({ schemaName: String(r[0] ?? ''), tableName: String(r[1] ?? ''), rlsEnabled: r[2] === 't' || r[2] === 'true', policyName: String(r[3] ?? ''), roles: String(r[4] ?? ''), cmd: String(r[5] ?? ''), usingExpr: String(r[6] ?? ''), withCheckExpr: String(r[7] ?? '') })),
  mapSequences: rows => rows.map(r => {
    const maxVal = String(r[5] ?? '')
    const lastVal = r[8] ? String(r[8]) : null
    const pct = lastVal && maxVal ? Number(lastVal) / Number(maxVal) : 0
    return { schemaName: String(r[0] ?? ''), sequenceName: String(r[1] ?? ''), dataType: String(r[2] ?? ''), startValue: String(r[3] ?? ''), minValue: String(r[4] ?? ''), maxValue: maxVal, increment: String(r[6] ?? ''), cycleOption: String(r[7] ?? ''), lastValue: lastVal, nearExhaust: pct > 0.9 }
  }),
  mapLargeObjects(rows) {
    if (rows.length === 0) return null
    const r = rows[0]
    return { totalCount: Number(r[0] ?? 0), totalSizeMb: Number(r[1] ?? 0), ownedCount: Number(r[2] ?? 0), orphanCount: Number(r[3] ?? 0) }
  },
  mapToastTables: rows => rows.map(r => ({ schemaName: String(r[0] ?? ''), tableName: String(r[1] ?? ''), toastSizeMb: Number(r[2] ?? 0), toastRelname: String(r[3] ?? '') })),
  dropExtension: name => `DROP EXTENSION IF EXISTS "${name}" CASCADE;`,
  createExtension: name => `CREATE EXTENSION IF NOT EXISTS "${name}";`,
  refreshMatView: (schema, name, concurrent) => concurrent
    ? `REFRESH MATERIALIZED VIEW CONCURRENTLY "${schema}"."${name}";`
    : `REFRESH MATERIALIZED VIEW "${schema}"."${name}";`,
}

const MAINTENANCE: MaintenanceStrategy = {
  listTablesIpc: { command: 'list_tables', args: (id, schema) => ({ id, schema }) },
  repackInstallSql: 'CREATE EXTENSION pg_repack;',
  ...createQueryStrategy([
    { key: 'autovac', build: schema => {
      const schemaFilter = schema ? `AND schemaname = '${schema}'` : "AND schemaname NOT IN ('pg_catalog','information_schema','pg_toast')"
      return `SELECT schemaname, relname,
          n_live_tup, n_dead_tup,
          CASE WHEN n_live_tup + n_dead_tup > 0
            THEN ROUND(100.0 * n_dead_tup / (n_live_tup + n_dead_tup), 1) ELSE 0 END AS dead_pct,
          COALESCE(last_autovacuum::text, '') AS last_autovacuum,
          COALESCE(last_autoanalyze::text, '') AS last_autoanalyze,
          autovacuum_count + vacuum_count AS vacuum_count
        FROM pg_stat_user_tables
        WHERE 1=1 ${schemaFilter}
        ORDER BY n_dead_tup DESC
        LIMIT 50`
    } },
    { key: 'bloat', build: schema => {
      const schemaFilter = schema ? `AND schemaname = '${schema}'` : "AND schemaname NOT IN ('pg_catalog','information_schema','pg_toast')"
      return `SELECT schemaname, tablename,
          ROUND(pg_total_relation_size(schemaname||'.'||tablename) / 1024.0 / 1024.0, 2) AS real_mb,
          ROUND((pg_total_relation_size(schemaname||'.'||tablename) - pg_relation_size(schemaname||'.'||tablename)) / 1024.0 / 1024.0, 2) AS extra_mb,
          CASE WHEN pg_total_relation_size(schemaname||'.'||tablename) > 0
            THEN ROUND(100.0 * (pg_total_relation_size(schemaname||'.'||tablename) - pg_relation_size(schemaname||'.'||tablename)) / pg_total_relation_size(schemaname||'.'||tablename), 1)
            ELSE 0 END AS extra_pct
        FROM pg_tables
        WHERE 1=1 ${schemaFilter}
        ORDER BY extra_mb DESC
        LIMIT 30`
    } },
    { key: 'xid', sql: `SELECT datname,
          age(datfrozenxid) AS age,
          CAST(current_setting('autovacuum_freeze_max_age') AS bigint) AS max_freeze_age
        FROM pg_database
        WHERE datname NOT IN ('template0', 'template1')
        ORDER BY age DESC` },
    { key: 'availableRepack', sql: "SELECT name FROM pg_available_extensions WHERE name IN ('pg_repack','pg_squeeze')" },
    { key: 'installedRepack', sql: "SELECT extname FROM pg_extension WHERE extname IN ('pg_repack','pg_squeeze')" },
    { key: 'repackTargets', build: schema => {
      const schemaFilter = schema ? `AND schemaname = '${schema.replace(/'/g, "''")}'` : `AND schemaname = 'public'`
      return `SELECT schemaname, relname,
          ROUND(pg_total_relation_size(schemaname||'.'||relname) / 1024.0 / 1024.0, 1) AS total_mb,
          CASE WHEN n_live_tup + n_dead_tup > 0
            THEN ROUND(100.0 * n_dead_tup / (n_live_tup + n_dead_tup), 1) ELSE 0 END AS dead_pct
        FROM pg_stat_user_tables
        WHERE 1=1 ${schemaFilter}
          AND (n_live_tup + n_dead_tup) > 10000
        ORDER BY n_dead_tup DESC
        LIMIT 20`
    } },
    { key: 'databaseAndUser', sql: 'SELECT current_database(), current_user' },
  ]),
  mapAutovac: rows => rows.map(r => ({ schemaName: String(r[0] ?? ''), tableName: String(r[1] ?? ''), nLiveTup: Number(r[2] ?? 0), nDeadTup: Number(r[3] ?? 0), deadPct: Number(r[4] ?? 0), lastAutovacuum: String(r[5] ?? ''), lastAutoanalyze: String(r[6] ?? ''), vacuumCount: Number(r[7] ?? 0) })),
  mapNames: rows => rows.map(r => String(r[0] ?? '')),
  mapBloat: rows => rows.map(r => ({ schemaName: String(r[0] ?? ''), tableName: String(r[1] ?? ''), realSizeMb: Number(r[2] ?? 0), extraSizeMb: Number(r[3] ?? 0), extraPct: Number(r[4] ?? 0), isIndex: false, bloatDesc: '' })),
  mapXid: rows => rows.map(r => {
    const age = Number(r[1] ?? 0), maxFreezeAge = Number(r[2] ?? 200000000)
    return { datname: String(r[0] ?? ''), age, maxFreezeAge, pct: Math.round((age / maxFreezeAge) * 100), risky: age > maxFreezeAge * 0.8 }
  }),
  mapRepackTargets: rows => rows.map(r => ({ schema: String(r[0] ?? ''), table: String(r[1] ?? ''), totalMb: Number(r[2] ?? 0), deadPct: Number(r[3] ?? 0) })),
  mapDatabaseAndUser: row => ({ database: String(row?.[0] ?? ''), user: String(row?.[1] ?? '') }),
  vacuumTarget(schema, table) {
    const target = table.trim()
      ? (schema ? `"${schema}"."${table.trim()}"` : `"${table.trim()}"`)
      : (schema ? `"${schema}"` : null)
    const previewTarget = table.trim()
      ? (schema ? `"${schema}"."${table.trim()}"` : `"${table.trim()}"`)
      : (schema ? `"${schema}"` : '<当前 search_path>')
    return { target, previewTarget }
  },
  vacuum(mode, verbose, target) {
    let sql = mode
    if (verbose && mode !== 'ANALYZE') sql += ' (VERBOSE)'
    if (target) sql += ` ${target}`
    else if (!target && mode === 'VACUUM FULL') sql = 'VACUUM FULL'
    return sql
  },
  vacuumPreview(mode, verbose, schema, table) {
    const { previewTarget } = this.vacuumTarget(schema, table)
    return `${mode}${verbose && mode !== 'ANALYZE' ? ' (VERBOSE)' : ''} ${previewTarget}`
  },
  reindex(target, schema, name, concurrently) {
    return `REINDEX${concurrently ? ' CONCURRENTLY' : ''} ${target} ${
      schema && target !== 'DATABASE' ? `"${schema}"."${name.trim()}"` : `"${name.trim()}"`
    }`
  },
  repackCommand(tool, host, port, user, database, table) {
    if (tool === 'pg_repack') {
      const tFlag = table.trim() ? `-t ${table.trim()}` : ''
      return `pg_repack -h ${host} -p ${port} -U ${user || '<user>'} -d ${database || '<dbname>'} ${tFlag} --no-order`
    }
    return `# pg_squeeze 通过 SQL 调用扩展函数\n-- 选择要压缩的表：\nSELECT squeeze.squeeze_table('${(table.trim() || 'public.your_table').replace('.', "', '")}');`
  },
}

const PARTITION: PartitionStrategy = {
  ...createQueryStrategy([
    { key: 'tables', build: schema => {
      const schemaFilter = schema ? `AND n.nspname = '${schema.replace(/'/g, "''")}'` : ''
      return `SELECT n.nspname, c.relname,
          pt.partstrat::text,
          pg_get_partkeydef(c.oid),
          (SELECT count(*) FROM pg_inherits WHERE inhparent = c.oid)::int
        FROM pg_partitioned_table pt
        JOIN pg_class c ON c.oid = pt.partrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE c.relkind = 'p'
        ${schemaFilter}
        ORDER BY n.nspname, c.relname`
    } },
    { key: 'children', build: (schema, table) => `SELECT n.nspname, c.relname,
          pg_get_expr(c.relpartbound, c.oid),
          EXISTS(SELECT 1 FROM pg_inherits pi WHERE pi.inhparent = c.oid) AS is_sub_partitioned,
          c.reltuples::bigint,
          pg_total_relation_size(c.oid) / 1024 / 1024
        FROM pg_inherits i
        JOIN pg_class c ON c.oid = i.inhrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE i.inhparent = (SELECT c2.oid FROM pg_class c2 JOIN pg_namespace n2 ON n2.oid = c2.relnamespace WHERE n2.nspname = '${schema.replace(/'/g, "''")}' AND c2.relname = '${table.replace(/'/g, "''")}')
        ORDER BY c.relname` },
  ]),
  mapTables: rows => rows.map(r => ({ schemaName: String(r[0] ?? ''), tableName: String(r[1] ?? ''), partStrategy: String(r[2] ?? ''), partKeyExpr: String(r[3] ?? ''), partCount: Number(r[4] ?? 0) })),
  mapChildren: rows => rows.map(r => ({
    schemaName: String(r[0] ?? ''), tableName: String(r[1] ?? ''), partBound: String(r[2] ?? ''),
    isSubPartitioned: r[3] === 't' || r[3] === 'true', rowEstimate: Number(r[4] ?? 0), sizeMb: Number(r[5] ?? 0),
    isLeaf: r[3] !== 't' && r[3] !== 'true',
  })),
  mapStrategy: value => ({ r: 'RANGE', l: 'LIST', h: 'HASH' } as Record<string, string>)[value] ?? value,
  boundPlaceholder: (value, create) => value === 'r'
    ? `FOR VALUES FROM ('2025-01-01') TO ('${create ? '2025-04-01' : '2026-01-01'}')`
    : value === 'l'
      ? `FOR VALUES IN ('${create ? 'A' : 'CN'}', '${create ? 'B' : 'US'}')`
      : `FOR VALUES WITH (MODULUS 4, REMAINDER ${create ? '1' : '0'})`,
  detach: (schema, table, childSchema, childTable) => `ALTER TABLE "${schema}"."${table}" DETACH PARTITION "${childSchema}"."${childTable}";`,
  attach: (schema, table, childTable, bound) => `ALTER TABLE "${schema}"."${table}" ATTACH PARTITION ${childTable.trim()} ${bound.trim()};`,
  create: (schema, table, childTable, bound) => `CREATE TABLE "${schema}"."${childTable.trim()}" PARTITION OF "${schema}"."${table}" ${bound.trim()};`,
  attachPreview: (schema, table, childTable, bound) => `ALTER TABLE "${schema}"."${table}" ATTACH PARTITION ${childTable} ${bound};`,
  createPreview: (schema, table, childTable, bound) => `CREATE TABLE "${schema}"."${childTable}" PARTITION OF "${schema}"."${table}" ${bound};`,
}

const ROLES: RolesStrategy = {
  listSql: `SELECT r.rolname, r.rolsuper, r.rolcanlogin, r.rolcreaterole,
          r.rolcreatedb, r.rolreplication, r.rolbypassrls,
          r.rolconnlimit, r.rolvaliduntil::text,
          COALESCE(array_to_string(ARRAY(
            SELECT m.rolname FROM pg_auth_members am
            JOIN pg_roles m ON m.oid = am.roleid
            WHERE am.member = r.oid
          ), ', '), ''),
          COALESCE(array_to_string(ARRAY(
            SELECT m.rolname FROM pg_auth_members am
            JOIN pg_roles m ON m.oid = am.member
            WHERE am.roleid = r.oid
          ), ', '), '')
        FROM pg_roles r
        ORDER BY r.rolcanlogin DESC, r.rolname`,
  mapRoles: rows => rows.map(r => ({
    name: String(r[0] ?? ''), superuser: r[1] === 't' || r[1] === 'true', canLogin: r[2] === 't' || r[2] === 'true',
    createRole: r[3] === 't' || r[3] === 'true', createDb: r[4] === 't' || r[4] === 'true', replication: r[5] === 't' || r[5] === 'true',
    bypassRls: r[6] === 't' || r[6] === 'true', connLimit: Number(r[7] ?? -1), validUntil: r[8] ? String(r[8]) : null,
    memberOf: r[9] ? String(r[9]).split(', ').filter(Boolean) : [], members: r[10] ? String(r[10]).split(', ').filter(Boolean) : [],
  })),
  maskPassword: sql => sql.replace(/PASSWORD '[^']*'/, "PASSWORD '***'"),
  grant: (role, target) => `GRANT "${role}" TO "${target}";`,
  revoke: (role, target) => `REVOKE "${role}" FROM "${target}";`,
  previewCreate: (name, password) => `CREATE ROLE "${name}"${password ? ' LOGIN' : ' NOLOGIN'};`,
  create: (name, password) => `CREATE ROLE "${name}" LOGIN PASSWORD '${password.replace(/'/g, "''")}'`,
  drop: name => `DROP ROLE IF EXISTS "${name}";`,
  password: (target, password, masked = false) => `ALTER ROLE "${target}" PASSWORD '${masked ? '***' : password.replace(/'/g, "''")}'${masked ? ';' : ''}`,
}

const VECTOR: VectorStrategy = {
  operators: [
    { value: '<->', label: 'L2 距离（欧氏）' },
    { value: '<=>', label: '余弦距离' },
    { value: '<#>', label: '负内积' },
  ],
  infoIpc: { command: 'pg_vector_info', args: id => ({ id }) },
  queryIpc: (id, sql) => ({ command: 'execute_query', args: { id, sql } }),
  buildQuery({ schema, table, column, vectorText, dimensions, operator, topK }) {
    const parts = vectorText.split(',').map(s => s.trim()).filter(s => s.length > 0)
    if (parts.length === 0) return { error: '请输入查询向量（逗号分隔的数字）' }
    const nums = parts.map(Number)
    if (nums.some(n => !Number.isFinite(n))) return { error: '查询向量含非法数字' }
    if (dimensions && nums.length !== dimensions) {
      return { error: `向量维度不匹配：该列为 ${dimensions} 维，输入了 ${nums.length} 维` }
    }
    const k = Math.max(1, Math.min(1000, topK || 10))
    const q = `"${column}" ${operator} '[${nums.join(',')}]'`
    return { sql: `SELECT *, ${q} AS _distance FROM "${schema}"."${table}" ORDER BY ${q} LIMIT ${k}` }
  },
}

const REPLICATION: ReplicationStrategy = {
  ...createQueryStrategy([
    { key: 'role', sql: 'SELECT pg_is_in_recovery()' },
    { key: 'physical', sql: `SELECT pid, application_name,
          client_addr::text,
          state, sent_lsn::text, write_lsn::text, flush_lsn::text, replay_lsn::text,
          COALESCE(EXTRACT(milliseconds FROM write_lag), 0)::bigint,
          COALESCE(EXTRACT(milliseconds FROM flush_lag), 0)::bigint,
          COALESCE(EXTRACT(milliseconds FROM replay_lag), 0)::bigint,
          sync_state
        FROM pg_stat_replication
        ORDER BY application_name` },
    { key: 'slots', sql: `SELECT slot_name, plugin, slot_type,
          database, active, restart_lsn::text,
          COALESCE(confirmed_flush_lsn::text, ''),
          COALESCE(wal_status, 'unknown'),
          COALESCE(safe_wal_size::bigint / 1024 / 1024, NULL)::bigint
        FROM pg_replication_slots
        ORDER BY active DESC, slot_name` },
    { key: 'logical', sql: `SELECT s.subname,
          s.subconninfo,
          COALESCE(s.subslotname, ''),
          array_to_string(s.subpublications, ', '),
          s.subenabled,
          COALESCE(ss.worker_count, 0)::bigint,
          COALESCE(ss.received_lsn::text, ''),
          COALESCE(ss.latest_end_lsn::text, ''),
          COALESCE(ss.latest_end_time::text, '')
        FROM pg_subscription s
        LEFT JOIN (
          SELECT subid,
            count(*) AS worker_count,
            max(received_lsn) AS received_lsn,
            max(latest_end_lsn) AS latest_end_lsn,
            max(latest_end_time) AS latest_end_time
          FROM pg_stat_subscription
          GROUP BY subid
        ) ss ON ss.subid = s.oid
        ORDER BY s.subname` },
    { key: 'wal', build: isPrimary => {
      const currentLsn = isPrimary === 'true' ? 'pg_current_wal_lsn()' : 'pg_last_wal_receive_lsn()'
      return `SELECT 'current_wal_lsn', ${currentLsn}::text
        UNION ALL SELECT 'wal_segment_size', (pg_walfile_name_offset(${currentLsn})).offset::text
        UNION ALL SELECT 'archiver_archived_count', archived_count::text
        FROM pg_stat_archiver
        UNION ALL SELECT 'archiver_failed_count', failed_count::text
        FROM pg_stat_archiver
        UNION ALL SELECT 'last_archived_wal', last_archived_wal::text
        FROM pg_stat_archiver
        UNION ALL SELECT 'last_failed_wal', COALESCE(last_failed_wal, '—')::text
        FROM pg_stat_archiver
        UNION ALL SELECT 'checkpoint_write_time', ROUND(checkpoint_write_time / 1000.0, 1)::text || 's'
        FROM pg_stat_bgwriter
        UNION ALL SELECT 'buffers_checkpoint', buffers_checkpoint::text
        FROM pg_stat_bgwriter`
    } },
    { key: 'syncSettings', sql: `SELECT name, setting FROM pg_settings
        WHERE name IN ('synchronous_standby_names', 'synchronous_commit')
        ORDER BY name` },
    { key: 'syncReplicas', sql: 'SELECT application_name, sync_state FROM pg_stat_replication ORDER BY application_name' },
  ]),
  mapPhysical: rows => rows.map(r => ({
    pid: Number(r[0] ?? 0), appName: String(r[1] ?? ''), clientAddr: String(r[2] ?? ''), state: String(r[3] ?? ''),
    sentLsn: String(r[4] ?? ''), writeLsn: String(r[5] ?? ''), flushLsn: String(r[6] ?? ''), replayLsn: String(r[7] ?? ''),
    writeLagMs: Number(r[8] ?? 0), flushLagMs: Number(r[9] ?? 0), replayLagMs: Number(r[10] ?? 0), syncState: String(r[11] ?? ''),
  })),
  mapSlots: rows => rows.map(r => ({
    slotName: String(r[0] ?? ''), plugin: String(r[1] ?? ''), slotType: String(r[2] ?? ''), database: r[3] ? String(r[3]) : null,
    active: r[4] === 'true' || r[4] === '1' || r[4] === 't', restartLsn: String(r[5] ?? ''), confirmedFlushLsn: String(r[6] ?? ''),
    walStatus: String(r[7] ?? 'unknown'), safeWalSizeMb: r[8] !== null ? Number(r[8]) : null,
  })),
  mapSubscriptions: rows => rows.map(r => ({
    subname: String(r[0] ?? ''), connectionInfo: String(r[1] ?? ''), slotName: String(r[2] ?? ''), publications: String(r[3] ?? ''),
    enabled: r[4] === 'true' || r[4] === '1' || r[4] === 't', workerCount: Number(r[5] ?? 0), receivedLsn: String(r[6] ?? ''),
    latestEndLsn: String(r[7] ?? ''), latestEndTime: String(r[8] ?? ''),
  })),
  mapWal: rows => rows.map(r => ({ name: String(r[0] ?? ''), value: String(r[1] ?? '') })),
  mapSyncSettings(rows) {
    const settingsMap: Record<string, string> = {}
    rows.forEach(r => { settingsMap[String(r[0] ?? '')] = String(r[1] ?? '') })
    const syncStandbyNames = settingsMap['synchronous_standby_names'] ?? ''
    const syncCommit = settingsMap['synchronous_commit'] ?? ''
    const rawList = syncStandbyNames.replace(/^(FIRST|ANY|QUORUM)\s+\d+\s*\(/, '').replace(/\)$/, '').trim()
    const configuredNames = rawList ? rawList.split(',').map(s => s.trim()).filter(Boolean) : []
    return { syncStandbyNames, syncCommit, configuredNames }
  },
  mapSyncReplicas(rows) {
    return {
      connectedApps: rows.map(r => String(r[0] ?? '')),
      syncReplicas: rows.filter(r => r[1] === 'sync').map(r => String(r[0] ?? '')),
    }
  },
  dropSlot: name => `SELECT pg_drop_replication_slot('${name}')`,
  mapPrimary: value => value === 'false' || value === '0',
  walQuery(isPrimary) { return this.query('wal', String(Boolean(isPrimary))) },
  mapSubscriptionsError: error => {
    const msg = String(error)
    return msg.includes("doesn't exist") || msg.includes('does not exist') ? 'ignore' : 'show'
  },
}

const FDW: FdwStrategy = {
  ...createQueryStrategy([
    { key: 'wrappers', sql: 'SELECT fdwname FROM pg_foreign_data_wrapper ORDER BY fdwname' },
    { key: 'servers', sql: `SELECT s.srvname, f.fdwname,
          COALESCE(array_to_string(s.srvoptions, ', '), '') AS options,
          r.rolname AS owner
        FROM pg_foreign_server s
        JOIN pg_foreign_data_wrapper f ON f.oid = s.srvfdw
        JOIN pg_roles r ON r.oid = s.srvowner
        ORDER BY s.srvname` },
    { key: 'userMappings', sql: `SELECT s.srvname,
          CASE WHEN r.rolname IS NULL THEN 'PUBLIC' ELSE r.rolname END AS mapped_user,
          COALESCE(array_to_string(u.umoptions, ', '), '') AS options
        FROM pg_user_mapping u
        JOIN pg_foreign_server s ON s.oid = u.umserver
        LEFT JOIN pg_roles r ON r.oid = u.umuser` },
    { key: 'foreignTables', sql: `SELECT n.nspname, c.relname, fs.srvname,
          COALESCE(array_to_string(ft.ftoptions, ', '), '') AS options
        FROM pg_foreign_table ft
        JOIN pg_class c ON c.oid = ft.ftrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        JOIN pg_foreign_server fs ON fs.oid = ft.ftserver
        ORDER BY n.nspname, c.relname` },
  ]),
  examples: ['CREATE EXTENSION postgres_fdw;', 'CREATE EXTENSION file_fdw;'],
  mapWrappers: rows => rows.map(r => String(r[0] ?? '')),
  mapServers: rows => rows.map(r => ({ name: String(r[0] ?? ''), fdwName: String(r[1] ?? ''), options: String(r[2] ?? ''), owner: String(r[3] ?? ''), userMappings: [], foreignTables: [] })),
  mapUserMappings(rows, servers) {
    for (const row of rows) {
      const server = servers.find(item => item.name === row[0])
      if (server) server.userMappings.push({ mappedUser: String(row[1] ?? ''), options: String(row[2] ?? '') })
    }
  },
  mapForeignTables(rows, servers) {
    for (const row of rows) {
      const server = servers.find(item => item.name === row[2])
      if (server) server.foreignTables.push({ schemaName: String(row[0] ?? ''), tableName: String(row[1] ?? ''), serverName: String(row[2] ?? ''), options: String(row[3] ?? '') })
    }
  },
  maskOptions: options => options.replace(/password\s*=\s*'[^']*'/gi, "password='***'"),
}

const PARTMAN: PartmanStrategy = {
  ...createQueryStrategy([
    { key: 'extension', sql: "SELECT extname FROM pg_extension WHERE extname = 'pg_partman'" },
    { key: 'config', build: schema => {
      const schemaFilter = schema ? `WHERE parent_table LIKE '${schema.replace(/'/g, "''")}%'` : ''
      return `SELECT parent_table, control, partition_type, partition_interval,
          retention, retention_keep_table, premake, automatic_maintenance,
          '' AS last_part,
          COALESCE(maintenance_last_run::text, '') AS last_run
        FROM partman.part_config
        ${schemaFilter}
        ORDER BY parent_table`
    } },
    { key: 'count', build: parentTable => `SELECT count(*) FROM pg_inherits i
            JOIN pg_class c ON c.oid = i.inhrelid
            JOIN pg_class p ON p.oid = i.inhparent
            JOIN pg_namespace n ON n.oid = p.relnamespace
            WHERE n.nspname||'.'||p.relname = '${parentTable.replace(/'/g, "''")}'` },
    { key: 'maintenanceProc', sql: 'SELECT partman.run_maintenance_proc();' },
  ]),
  installSql: 'CREATE SCHEMA partman; CREATE EXTENSION pg_partman SCHEMA partman;',
  isInstalled: rows => rows.length > 0,
  mapPartitionCount: rows => Number(rows[0]?.[0] ?? 0),
  maintenance: table => `SELECT partman.run_maintenance('${table.replace(/'/g, "''")}'::text, TRUE)`,
  nativeScript: (table, interval, colName) => `-- 原生声明式分区滚动创建示例（无 pg_partman）
-- 表：${table}，列：${colName}，间隔：${interval}
-- 每次维护窗口运行以下脚本（可挂 cron）
DO $$
DECLARE
  next_start DATE := date_trunc('${interval === 'daily' || interval === '1 day' ? 'day' : 'month'}', NOW() + INTERVAL '1 ${interval === 'daily' || interval === '1 day' ? 'day' : 'month'}');
  next_end   DATE := next_start + INTERVAL '1 ${interval === 'daily' || interval === '1 day' ? 'day' : 'month'}';
  part_name  TEXT := '${table}_' || to_char(next_start, 'YYYYMM');
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
    WHERE n.nspname||'.'||c.relname = part_name
  ) THEN
    EXECUTE format(
      'CREATE TABLE %I PARTITION OF ${table} FOR VALUES FROM (%L) TO (%L)',
      part_name, next_start, next_end
    );
    RAISE NOTICE '已创建分区：%', part_name;
  END IF;
END $$;`,
  async mapConfigRows(rows, count) {
    const result = []
    for (const r of rows) {
      const parentTable = String(r[0] ?? '')
      let totalPartitions = 0
      try { totalPartitions = await count(parentTable) } catch { /* baseline ignores count failures */ }
      result.push({
        parentTable, controlColumn: String(r[1] ?? ''), partitionType: String(r[2] ?? ''),
        partitionInterval: String(r[3] ?? ''), retention: r[4] ? String(r[4]) : null,
        retentionKeepTable: r[5] === 'true' || r[5] === 't', premake: Number(r[6] ?? 4),
        automaticMaintenance: String(r[7] ?? 'on'), lastPartitionCreated: String(r[8] ?? ''),
        lastRunTime: String(r[9] ?? ''), totalPartitions,
      })
    }
    return result
  },
}

const BOUNCER: BouncerStrategy = {
  commands: { pools: 'SHOW POOLS', clients: 'SHOW CLIENTS', servers: 'SHOW SERVERS', stats: 'SHOW STATS', config: 'SHOW CONFIG' },
  mapPoolMode: rows => String(rows[0]?.[10] ?? ''),
  mapPools: rows => rows.map(r => ({ database: String(r[0] ?? ''), user: String(r[1] ?? ''), clActive: Number(r[2] ?? 0), clWaiting: Number(r[3] ?? 0), svActive: Number(r[4] ?? 0), svIdle: Number(r[5] ?? 0), svUsed: Number(r[6] ?? 0), svTested: Number(r[7] ?? 0), svLogin: Number(r[8] ?? 0), maxwait: Number(r[9] ?? 0), poolMode: String(r[10] ?? '') })),
  mapClients: rows => rows.map(r => ({ type: String(r[0] ?? ''), user: String(r[1] ?? ''), database: String(r[2] ?? ''), state: String(r[3] ?? ''), addr: String(r[4] ?? ''), port: String(r[5] ?? ''), localAddr: String(r[6] ?? ''), localPort: String(r[7] ?? ''), waitTime: Number(r[8] ?? 0), age: Number(r[9] ?? 0) })),
  mapServers: rows => rows.map(r => ({ type: String(r[0] ?? ''), user: String(r[1] ?? ''), database: String(r[2] ?? ''), state: String(r[3] ?? ''), addr: String(r[4] ?? ''), port: String(r[5] ?? ''), localAddr: String(r[6] ?? ''), localPort: String(r[7] ?? ''), linkPtr: String(r[8] ?? ''), age: Number(r[9] ?? 0) })),
  mapStats(columns, rows) {
    const idx = (...names: string[]) => {
      for (const name of names) {
        const i = columns.findIndex(c => c.toLowerCase() === name)
        if (i >= 0) return i
      }
      return -1
    }
    const at = (r: (string | null)[], i: number) => i >= 0 ? Number(r[i] ?? 0) : 0
    const iReq = idx('total_query_count', 'total_requests'), iRecv = idx('total_received'), iSent = idx('total_sent'), iQt = idx('total_query_time'), iAvg = idx('avg_query_time', 'avg_req')
    return rows.map(r => ({ database: String(r[0] ?? ''), totalRequests: at(r, iReq), totalReceived: at(r, iRecv), totalSent: at(r, iSent), totalQueryTime: at(r, iQt), avgReqTime: at(r, iAvg) }))
  },
  mapConfig: rows => rows.map(r => ({ key: String(r[0] ?? ''), value: String(r[1] ?? ''), changeable: String(r[2] ?? '') })),
}

const PG_LIKE_TYPES: readonly ConnType[] = ['postgres', 'kingBase', 'openGauss']
const STRATEGIES: Partial<Record<ConnType, PgDbaToolStrategy>> = Object.fromEntries(
  PG_LIKE_TYPES.map(connType => [connType, {
    connType,
    panels: { advanced: ADVANCED, maintenance: MAINTENANCE, partition: PARTITION, roles: ROLES, vector: VECTOR, replication: REPLICATION, fdw: FDW, partman: PARTMAN, bouncer: BOUNCER },
  }]),
)

export function selectPgDbaToolStrategy(connType: ConnType | string): PgDbaToolStrategy | null {
  return STRATEGIES[connType as ConnType] ?? null
}
