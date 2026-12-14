import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectPgDbaToolStrategy } from './pgDbaToolStrategies.ts'

const connTypes: ConnType[] = ['postgres', 'kingBase', 'openGauss']
const unsupportedTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'sqlite', 'redis', 'tidb', 'oceanBase', 'mariadb',
  'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes all nine PG DBA panels only for their existing PostgreSQL-family ConnTypes', () => {
  for (const connType of connTypes) {
    const strategy = selectPgDbaToolStrategy(connType)
    assert.ok(strategy, connType)
    assert.equal(strategy.connType, connType)
    assert.deepEqual(Object.keys(strategy.panels).sort(), ['advanced', 'bouncer', 'fdw', 'maintenance', 'partition', 'partman', 'replication', 'roles', 'vector'])
  }
  for (const connType of unsupportedTypes) assert.equal(selectPgDbaToolStrategy(connType), null, connType)
  const reference = selectPgDbaToolStrategy('postgres')!.panels
  for (const connType of connTypes.slice(1)) {
    assert.deepEqual(selectPgDbaToolStrategy(connType)!.panels, reference, connType)
  }
})

test('preserves every Advanced panel query and DDL output for all three ConnTypes', () => {
  const postgres = selectPgDbaToolStrategy('postgres')!
  const { advanced } = postgres.panels
  assert.deepEqual(advanced.queries.map(query => query.key), [
    'extensions', 'matViews', 'tablespaces', 'rls', 'sequences', 'largeObjects', 'toastTables',
  ])
  assert.equal(advanced.queries[0].sql, `SELECT ae.name,
          COALESCE(ae.default_version, ''),
          ie.extversion AS installed_version,
          COALESCE(ae.comment, '')
        FROM pg_available_extensions ae
        LEFT JOIN pg_extension ie ON ie.extname = ae.name
        ORDER BY (ie.extversion IS NOT NULL) DESC, ae.name`)
  assert.equal(advanced.queries[1].sql, `SELECT mv.schemaname, mv.matviewname,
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
        ORDER BY mv.schemaname, mv.matviewname`)
  assert.equal(advanced.dropExtension('vector'), 'DROP EXTENSION IF EXISTS "vector" CASCADE;')
  assert.equal(advanced.createExtension('vector'), 'CREATE EXTENSION IF NOT EXISTS "vector";')
  assert.equal(advanced.refreshMatView('app', 'mv', true), 'REFRESH MATERIALIZED VIEW CONCURRENTLY "app"."mv";')
  assert.equal(advanced.refreshMatView('app', 'mv', false), 'REFRESH MATERIALIZED VIEW "app"."mv";')
  for (const connType of connTypes) {
    assert.deepEqual(selectPgDbaToolStrategy(connType)!.panels.advanced, advanced, connType)
  }
})

test('preserves Maintenance query order, schema filtering, destructive SQL and generated repack commands', () => {
  const strategy = selectPgDbaToolStrategy('postgres')!.panels.maintenance
  assert.deepEqual(strategy.queries.map(query => query.key), [
    'autovac', 'bloat', 'xid', 'availableRepack', 'installedRepack', 'repackTargets', 'databaseAndUser',
  ])
  assert.match(strategy.queries[0].build('a\'b'), /AND schemaname = 'a'b'/)
  assert.match(strategy.queries[0].build(), /AND schemaname NOT IN \('pg_catalog','information_schema','pg_toast'\)/)
  assert.equal(strategy.queries[4].sql, "SELECT extname FROM pg_extension WHERE extname IN ('pg_repack','pg_squeeze')")
  assert.equal(strategy.vacuum('VACUUM FULL', true, '"app"."events"'), 'VACUUM FULL (VERBOSE) "app"."events"')
  assert.equal(strategy.vacuum('VACUUM FULL', false, null), 'VACUUM FULL')
  assert.equal(strategy.vacuum('ANALYZE', true, '"app"."events"'), 'ANALYZE "app"."events"')
  assert.equal(strategy.reindex('TABLE', 'app', 'events', true), 'REINDEX CONCURRENTLY TABLE "app"."events"')
  assert.equal(strategy.reindex('DATABASE', 'app', 'db', false), 'REINDEX DATABASE "db"')
  assert.equal(strategy.repackCommand('pg_repack', 'host', '5432', 'user', 'db', 'app.events'), 'pg_repack -h host -p 5432 -U user -d db -t app.events --no-order')
  assert.equal(strategy.repackCommand('pg_squeeze', 'host', '5432', 'user', 'db', "app.e'vents"), `# pg_squeeze 通过 SQL 调用扩展函数
-- 选择要压缩的表：
SELECT squeeze.squeeze_table('app', 'e'vents');`)
})

test('preserves Partition metadata SQL, DDL, previews, and quote escaping behavior', () => {
  const strategy = selectPgDbaToolStrategy('postgres')!.panels.partition
  assert.deepEqual(strategy.queries.map(query => query.key), ['tables', 'children'])
  assert.match(strategy.queries[0].build("a'b"), /AND n\.nspname = 'a''b'/)
  assert.match(strategy.queries[1].build("s'", "t'"), /n2\.nspname = 's'''.*c2\.relname = 't'''/)
  assert.equal(strategy.detach('s', 't', 'cs', 'ct'), 'ALTER TABLE "s"."t" DETACH PARTITION "cs"."ct";')
  assert.equal(strategy.attach('s', 't', 'child', 'FOR VALUES IN (1)'), 'ALTER TABLE "s"."t" ATTACH PARTITION child FOR VALUES IN (1);')
  assert.equal(strategy.create('s', 't', 'child', 'FOR VALUES IN (1)'), 'CREATE TABLE "s"."child" PARTITION OF "s"."t" FOR VALUES IN (1);')
  assert.equal(strategy.attachPreview('s', 't', 'child', 'bound'), 'ALTER TABLE "s"."t" ATTACH PARTITION child bound;')
  assert.equal(strategy.createPreview('s', 't', 'child', 'bound'), 'CREATE TABLE "s"."child" PARTITION OF "s"."t" bound;')
})

test('preserves role listing, role SQL preview/execution, and password quoting', () => {
  const strategy = selectPgDbaToolStrategy('postgres')!.panels.roles
  assert.equal(strategy.listSql, `SELECT r.rolname, r.rolsuper, r.rolcanlogin, r.rolcreaterole,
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
        ORDER BY r.rolcanlogin DESC, r.rolname`)
  assert.equal(strategy.grant('r', 'u'), 'GRANT "r" TO "u";')
  assert.equal(strategy.revoke('r', 'u'), 'REVOKE "r" FROM "u";')
  assert.equal(strategy.previewCreate('r', ''), 'CREATE ROLE "r" NOLOGIN;')
  assert.equal(strategy.previewCreate('r', 'pw'), 'CREATE ROLE "r" LOGIN;')
  assert.equal(strategy.create('r', "p'w"), `CREATE ROLE "r" LOGIN PASSWORD 'p''w'`)
  assert.equal(strategy.drop('r'), 'DROP ROLE IF EXISTS "r";')
  assert.equal(strategy.password('r', '***', true), `ALTER ROLE "r" PASSWORD '***';`)
  assert.equal(strategy.password('r', "p'w", false), `ALTER ROLE "r" PASSWORD 'p''w'`)
})

test('preserves pgvector IPC arguments, validation messages, clamping and SQL', () => {
  const strategy = selectPgDbaToolStrategy('postgres')!.panels.vector
  assert.deepEqual({ command: strategy.infoIpc.command, args: strategy.infoIpc.args('c1') }, { command: 'pg_vector_info', args: { id: 'c1' } })
  assert.deepEqual(strategy.queryIpc('c1', 'SELECT 1'), { command: 'execute_query', args: { id: 'c1', sql: 'SELECT 1' } })
  const args = { schema: 'public', table: 'items', column: 'embedding', vectorText: '0.1, 0.2', dimensions: 2, operator: '<=>', topK: 10 }
  assert.deepEqual(strategy.buildQuery(args), {
    sql: `SELECT *, "embedding" <=> '[0.1,0.2]' AS _distance FROM "public"."items" ORDER BY "embedding" <=> '[0.1,0.2]' LIMIT 10`,
  })
  assert.deepEqual(strategy.buildQuery({ ...args, vectorText: '' }), { error: '请输入查询向量（逗号分隔的数字）' })
  assert.deepEqual(strategy.buildQuery({ ...args, vectorText: 'NaN,1' }), { error: '查询向量含非法数字' })
  assert.deepEqual(strategy.buildQuery({ ...args, vectorText: '1', dimensions: 2 }), { error: '向量维度不匹配：该列为 2 维，输入了 1 维' })
  assert.match(strategy.buildQuery({ ...args, topK: 5000 }).sql!, /LIMIT 1000$/)
})

test('preserves partition row conversion for PostgreSQL, KingBase, and openGauss', () => {
  for (const connType of connTypes) {
    const strategy = selectPgDbaToolStrategy(connType)!.panels.partition
    assert.deepEqual(strategy.mapTables([
      ['app', 'events', 'r', 'RANGE (created_at)', '2'],
      [null, null, null, null, null],
    ]), [
      { schemaName: 'app', tableName: 'events', partStrategy: 'r', partKeyExpr: 'RANGE (created_at)', partCount: 2 },
      { schemaName: '', tableName: '', partStrategy: '', partKeyExpr: '', partCount: 0 },
    ], connType)
    assert.deepEqual(strategy.mapChildren([
      ['app', 'events_1', 'FOR VALUES IN (1)', 't', '42', '3'],
      ['app', 'events_2', null, 'false', null, null],
    ]), [
      { schemaName: 'app', tableName: 'events_1', partBound: 'FOR VALUES IN (1)', isSubPartitioned: true, rowEstimate: 42, sizeMb: 3, isLeaf: false },
      { schemaName: 'app', tableName: 'events_2', partBound: '', isSubPartitioned: false, rowEstimate: 0, sizeMb: 0, isLeaf: true },
    ], connType)
    assert.equal(strategy.mapStrategy('r'), 'RANGE', connType)
    assert.equal(strategy.mapStrategy('x'), 'x', connType)
    assert.equal(strategy.boundPlaceholder('r', false), "FOR VALUES FROM ('2025-01-01') TO ('2026-01-01')", connType)
    assert.equal(strategy.boundPlaceholder('r', true), "FOR VALUES FROM ('2025-01-01') TO ('2025-04-01')", connType)
  }
})

test('preserves replication result conversion, sync parsing, WAL values, and error classification', () => {
  for (const connType of connTypes) {
    const strategy = selectPgDbaToolStrategy(connType)!.panels.replication
    assert.equal(strategy.mapPrimary('false'), true, connType)
    assert.equal(strategy.mapPrimary('0'), true, connType)
    assert.equal(strategy.mapPrimary('true'), false, connType)
    assert.deepEqual(strategy.mapPhysical([['12', 'replica', null, 'streaming', '0/1', '0/2', '0/3', '0/4', null, '5', '6', 'sync']]), [
      { pid: 12, appName: 'replica', clientAddr: '', state: 'streaming', sentLsn: '0/1', writeLsn: '0/2', flushLsn: '0/3', replayLsn: '0/4', writeLagMs: 0, flushLagMs: 5, replayLagMs: 6, syncState: 'sync' },
    ], connType)
    assert.deepEqual(strategy.mapSlots([['slot', null, 'logical', null, 't', null, '0/9', null, null]]), [
      { slotName: 'slot', plugin: '', slotType: 'logical', database: null, active: true, restartLsn: '', confirmedFlushLsn: '0/9', walStatus: 'unknown', safeWalSizeMb: null },
    ], connType)
    assert.deepEqual(strategy.mapSubscriptions([['sub', 'host=x', null, 'pub', '1', '2', null, '0/2', null]]), [
      { subname: 'sub', connectionInfo: 'host=x', slotName: '', publications: 'pub', enabled: true, workerCount: 2, receivedLsn: '', latestEndLsn: '0/2', latestEndTime: '' },
    ], connType)
    assert.deepEqual(strategy.mapWal([['current_wal_lsn', null]]), [{ name: 'current_wal_lsn', value: '' }], connType)
    assert.deepEqual(strategy.mapSyncSettings([['synchronous_standby_names', 'FIRST 2 (a, b)'], ['synchronous_commit', 'remote_apply']]), {
      syncStandbyNames: 'FIRST 2 (a, b)', syncCommit: 'remote_apply', configuredNames: ['a', 'b'],
    }, connType)
    assert.deepEqual(strategy.mapSyncReplicas([['replica-a', 'sync'], ['replica-b', 'async']]), {
      connectedApps: ['replica-a', 'replica-b'], syncReplicas: ['replica-a'],
    }, connType)
    assert.equal(strategy.mapSubscriptionsError(new Error("relation \"pg_subscription\" doesn't exist")), 'ignore', connType)
    assert.equal(strategy.mapSubscriptionsError(new Error('permission denied')), 'show', connType)
    assert.equal(strategy.query('wal', 'true'), strategy.query('wal', 'false').replaceAll('pg_last_wal_receive_lsn()', 'pg_current_wal_lsn()'), connType)
    assert.equal(strategy.walQuery(null), strategy.query('wal', 'false'), connType)
    assert.equal(strategy.walQuery(true), strategy.query('wal', 'true'), connType)
  }
})

test('exposes replication queries through the shared query API', () => {
  const replication = selectPgDbaToolStrategy('postgres')!.panels.replication
  assert.equal(replication.query('role'), 'SELECT pg_is_in_recovery()')
  assert.equal(replication.walQuery(true), replication.query('wal', 'true'))
})

test('keeps all nine panel operation surfaces present and consistent across ConnTypes', () => {
  for (const connType of connTypes) {
    const { advanced, maintenance, partition, roles, vector, replication, fdw, partman, bouncer } = selectPgDbaToolStrategy(connType)!.panels
    assert.deepEqual(advanced.queries.map(query => query.key), ['extensions', 'matViews', 'tablespaces', 'rls', 'sequences', 'largeObjects', 'toastTables'], connType)
    assert.deepEqual(maintenance.queries.map(query => query.key), ['autovac', 'bloat', 'xid', 'availableRepack', 'installedRepack', 'repackTargets', 'databaseAndUser'], connType)
    assert.deepEqual(maintenance.vacuumTarget('app', 'events'), { target: '"app"."events"', previewTarget: '"app"."events"' }, connType)
    assert.equal(maintenance.repackInstallSql, 'CREATE EXTENSION pg_repack;', connType)
    assert.deepEqual(partition.queries.map(query => query.key), ['tables', 'children'], connType)
    assert.equal(roles.listSql.includes('FROM pg_roles r'), true, connType)
    assert.equal(roles.maskPassword("ALTER ROLE \"u\" PASSWORD 'secret';"), "ALTER ROLE \"u\" PASSWORD '***';", connType)
    assert.equal(vector.infoIpc.command, 'pg_vector_info', connType)
    assert.deepEqual(replication.queries.map(query => query.key), ['role', 'physical', 'slots', 'logical', 'wal', 'syncSettings', 'syncReplicas'], connType)
    assert.deepEqual(fdw.queries.map(query => query.key), ['wrappers', 'servers', 'userMappings', 'foreignTables'], connType)
    assert.equal(fdw.query('wrappers'), 'SELECT fdwname FROM pg_foreign_data_wrapper ORDER BY fdwname', connType)
    assert.deepEqual(partman.queries.map(query => query.key), ['extension', 'config', 'count', 'maintenanceProc'], connType)
    assert.equal(partman.query('extension'), "SELECT extname FROM pg_extension WHERE extname = 'pg_partman'", connType)
    assert.deepEqual(Object.values(bouncer.commands), ['SHOW POOLS', 'SHOW CLIENTS', 'SHOW SERVERS', 'SHOW STATS', 'SHOW CONFIG'], connType)
    assert.equal(bouncer.mapPoolMode([['db', 'user', '1', '0', '1', '0', '0', '0', '0', '0', 'transaction']]), 'transaction', connType)
    assert.deepEqual(fdw.examples, ['CREATE EXTENSION postgres_fdw;', 'CREATE EXTENSION file_fdw;'], connType)
    assert.equal(fdw.maskOptions("host='db' password='secret'"), "host='db' password='***'", connType)
    assert.equal(partman.installSql, 'CREATE SCHEMA partman; CREATE EXTENSION pg_partman SCHEMA partman;', connType)
    assert.equal(partman.isInstalled([['pg_partman']]), true, connType)
    assert.equal(partman.isInstalled([]), false, connType)
    assert.equal(partman.mapPartitionCount([[null]]), 0, connType)
  }
})

test('covers database value adapters for every panel and all three ConnTypes', async () => {
  for (const connType of connTypes) {
    const { advanced, maintenance, partition, roles, vector, replication, fdw, partman, bouncer } = selectPgDbaToolStrategy(connType)!.panels
    assert.deepEqual(advanced.mapExtensions([['vector', null, '0.7', null]]), [{ name: 'vector', defaultVersion: '', installedVersion: '0.7', comment: '' }], connType)
    assert.deepEqual(advanced.mapMatViews([['app', 'mv', 't', null, '4', '5', '1']]), [{ schemaName: 'app', matViewName: 'mv', isPopulated: true, lastRefresh: null, rowEstimate: 4, sizeMb: 5, hasUniqueIndex: true }], connType)
    assert.deepEqual(advanced.mapTablespaces([['ts', 'owner', '(默认)', '6', null]]), [{ name: 'ts', owner: 'owner', location: '(默认)', sizeMb: 6, optString: '' }], connType)
    assert.deepEqual(advanced.mapPolicies([['app', 't', 'true', 'p', 'PUBLIC', 'r', '', 'x']]), [{ schemaName: 'app', tableName: 't', rlsEnabled: true, policyName: 'p', roles: 'PUBLIC', cmd: 'r', usingExpr: '', withCheckExpr: 'x' }], connType)
    assert.equal(advanced.mapSequences([['app', 's', 'bigint', '1', '1', '100', '1', 'NO', '95']])[0]?.nearExhaust, true, connType)
    assert.deepEqual(advanced.mapLargeObjects([['1', '2', '1', '0']]), { totalCount: 1, totalSizeMb: 2, ownedCount: 1, orphanCount: 0 }, connType)
    assert.deepEqual(advanced.mapToastTables([['app', 't', '3', 'toast_t']]), [{ schemaName: 'app', tableName: 't', toastSizeMb: 3, toastRelname: 'toast_t' }], connType)
    assert.deepEqual(maintenance.mapNames([['pg_repack'], [null]]), ['pg_repack', ''], connType)
    assert.deepEqual(maintenance.mapAutovac([['app', 't', '10', '2', '16.7', null, null, '3']]), [{ schemaName: 'app', tableName: 't', nLiveTup: 10, nDeadTup: 2, deadPct: 16.7, lastAutovacuum: '', lastAutoanalyze: '', vacuumCount: 3 }], connType)
    assert.equal(maintenance.mapXid([['db', '80', '100']])[0]?.risky, false, connType)
    assert.deepEqual(maintenance.mapDatabaseAndUser(['db', 'u']), { database: 'db', user: 'u' }, connType)
    assert.equal(roles.mapRoles([['u', 't']])[0]?.superuser, true, connType)
    assert.equal(vector.queryIpc('c', 'select 1').args.id, 'c', connType)
    assert.deepEqual(fdw.mapWrappers([['postgres_fdw']]), ['postgres_fdw'], connType)
    const servers = fdw.mapServers([['s', 'postgres_fdw', '', 'owner']])
    fdw.mapUserMappings([['s', 'PUBLIC', "password='secret'"]], servers)
    fdw.mapForeignTables([['app', 'ft', 's', ''] ], servers)
    assert.deepEqual(servers[0]?.userMappings, [{ mappedUser: 'PUBLIC', options: "password='secret'" }], connType)
    assert.deepEqual(servers[0]?.foreignTables, [{ schemaName: 'app', tableName: 'ft', serverName: 's', options: '' }], connType)
    assert.equal((await partman.mapConfigRows([['app.t', 'created_at', 'range', '1 day', null, 't', '4', 'on', '', '']], async () => 2))[0]?.totalPartitions, 2, connType)
    assert.match(partman.nativeScript('s.t', 'daily', 'created_at'), /INTERVAL '1 day'/, connType)
    assert.equal(bouncer.mapPools([['db', 'u', '1']])[0]?.clActive, 1, connType)
    assert.equal(bouncer.mapClients([['C', 'u', 'db', 'active']])[0]?.state, 'active', connType)
    assert.equal(bouncer.mapServers([['S', 'u', 'db', 'active']])[0]?.state, 'active', connType)
    assert.deepEqual(bouncer.mapStats(['database', 'total_requests', 'total_received', 'total_sent', 'total_query_time', 'avg_req'], [['db', '2', '3', '4', '5', '6']]), [{ database: 'db', totalRequests: 2, totalReceived: 3, totalSent: 4, totalQueryTime: 5, avgReqTime: 6 }], connType)
    assert.deepEqual(bouncer.mapConfig([['key', 'value', 'yes']]), [{ key: 'key', value: 'value', changeable: 'yes' }], connType)
  }
})
