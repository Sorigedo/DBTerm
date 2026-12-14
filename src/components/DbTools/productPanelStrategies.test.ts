import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { DB_TOOL_IDS, isDbToolVisible } from './dbToolsCatalogStrategy.ts'
import { isDbToolRouteEligible } from './dbToolRouteEligibility.ts'
import {
  selectChLineagePanelStrategy,
  selectClickHousePanelStrategy,
  selectKbAuditPanelStrategy,
  selectKbMonitorPanelStrategy,
  selectOceanBasePanelStrategy,
  selectOgDbePerfPanelStrategy,
  selectOgIndexAdvisePanelStrategy,
  selectOgSecurityPanelStrategy,
  selectTidbPanelStrategy,
} from './productPanelStrategies.ts'

const selectors: [string, (connType: ConnType) => { id: string } | null, ConnType, string][] = [
  ['tidb', selectTidbPanelStrategy, 'tidb', 'tidb'],
  ['oceanBase', selectOceanBasePanelStrategy, 'oceanBase', 'oceanBase'],
  ['clickHouse', selectClickHousePanelStrategy, 'clickHouse', 'clickHouse'],
  ['chLineage', selectChLineagePanelStrategy, 'clickHouse', 'clickHouse'],
  ['ogDbePerf', selectOgDbePerfPanelStrategy, 'openGauss', 'openGauss'],
  ['ogSecurity', selectOgSecurityPanelStrategy, 'openGauss', 'openGauss'],
  ['ogIndexAdvise', selectOgIndexAdvisePanelStrategy, 'openGauss', 'openGauss'],
  ['kbMonitor', selectKbMonitorPanelStrategy, 'kingBase', 'kingBase'],
  ['kbAudit', selectKbAuditPanelStrategy, 'kingBase', 'kingBase'],
]

const allConnTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes each product panel only through its owning ConnType strategy', () => {
  for (const [panel, select, supportedType, strategyId] of selectors) {
    assert.equal(select(supportedType)?.id, strategyId, `${panel} supported route`)
    for (const connType of allConnTypes) {
      if (connType === supportedType) continue
      assert.equal(select(connType), null, `${panel} must reject ${connType}`)
    }
  }
})

test('keeps both route-entry type guards aligned with the full catalog matrix', () => {
  const directSource = readFileSync(new URL('./DbToolPanels.tsx', import.meta.url), 'utf8')
  const embeddedSource = readFileSync(new URL('./advancedEmbed.tsx', import.meta.url), 'utf8')
  const guard = '!isDbToolRouteEligible(tool, connType as ConnType)'

  for (const [name, source, entryStart] of [
    ['direct', directSource, directSource.indexOf('export default function DbToolPanels()')],
    ['embedded', embeddedSource, embeddedSource.indexOf('export function renderAdvancedEmbedded(')],
  ] as const) {
    const guardIndex = source.indexOf(`if (${guard})`, entryStart)
    const switchIndex = source.indexOf('switch (tool)', entryStart)
    assert.ok(entryStart >= 0, `${name} entry exists`)
    assert.ok(guardIndex > entryStart && guardIndex < switchIndex, `${name} catalog guard runs before dispatch`)
    assert.match(source, /import \{ isDbToolRouteEligible \} from '\.\/dbToolRouteEligibility'/)
    assert.doesNotMatch(source, /ROUTE_CONN_TYPES/)

    for (const tool of DB_TOOL_IDS) {
      for (const connType of allConnTypes) {
        const catalogAllows = isDbToolVisible(connType, tool)
        const routerAllows = isDbToolRouteEligible(tool, connType)
        assert.equal(routerAllows, catalogAllows, `${name} ${tool} on ${connType}`)
      }
    }
  }

  for (const connType of allConnTypes) {
    assert.equal(isDbToolRouteEligible('dbaPanel', connType), true, `DBA panel passthrough on ${connType}`)
    assert.equal(isDbToolRouteEligible('unknownTool', connType), true, `unknown tool passthrough on ${connType}`)
  }

  const directBody = directSource.slice(directSource.indexOf('export default function DbToolPanels()'))
  const directCases = [...directBody.matchAll(/case '([^']+)':/g)].map(([, id]) => id)
  const catalogDirectCases = directCases.filter(id => DB_TOOL_IDS.some(tool => tool === id))
  assert.deepEqual([...new Set(catalogDirectCases)].sort(), [...DB_TOOL_IDS].sort())
  assert.deepEqual(directCases.filter(id => !DB_TOOL_IDS.some(tool => tool === id)), ['dbaPanel'])
  assert.match(directBody, /if \(!isDbToolRouteEligible\(tool, connType as ConnType\)\)[\s\S]*?if \(tool === 'pgPitr'\)[\s\S]*?<PgPitrGuidePanel connType=[\s\S]*?return null\s*\}/)
  assert.match(directBody, /default:\s*panel = null/)

  const embeddedSetBlock = embeddedSource.match(/export const ADV_EMBEDDED = new Set<string>\(\[([\s\S]*?)\]\)/)?.[1]
  assert.ok(embeddedSetBlock, 'embedded capability set exists')
  const embeddedIds = [...embeddedSetBlock.matchAll(/'([^']+)'/g)].map(([, id]) => id)
  const embeddedBody = embeddedSource.slice(embeddedSource.indexOf('export function renderAdvancedEmbedded('))
  const embeddedCases = [...embeddedBody.matchAll(/case '([^']+)':/g)].map(([, id]) => id)
  assert.deepEqual([...new Set(embeddedCases)].sort(), [...embeddedIds].sort())
  assert.match(embeddedBody, /if \(tool === 'pgPitr'\) return <PgPitrGuidePanel embedded connType=/)
  assert.match(embeddedBody, /if \(tool\.startsWith\('mssql'\)\) return unsupportedEmbedding/)
  assert.match(embeddedBody, /default:\s+return unsupportedEmbedding/)
  assert.match(embeddedBody, /if \(!ADV_EMBEDDED\.has\(tool\)\) return unsupportedEmbedding/)

  for (const tool of DB_TOOL_IDS) {
    assert.equal(embeddedIds.includes(tool), embeddedCases.includes(tool), `${tool} embedded capability routes to a panel`)
    for (const connType of allConnTypes) {
      const catalogAllows = isDbToolVisible(connType, tool)
      const embeddedTypeAllows = isDbToolRouteEligible(tool, connType)
      const embeddedCanMount = embeddedTypeAllows && embeddedIds.includes(tool)
      assert.equal(embeddedTypeAllows, catalogAllows, `embedded guard ${tool} on ${connType}`)
      assert.equal(embeddedCanMount, catalogAllows && embeddedIds.includes(tool), `embedded mount ${tool} on ${connType}`)
    }
  }
})

test('keeps TiDB and OceanBase as separate product strategies', () => {
  assert.equal(selectTidbPanelStrategy('tidb')?.id, 'tidb')
  assert.equal(selectOceanBasePanelStrategy('oceanBase')?.id, 'oceanBase')
  assert.equal(selectTidbPanelStrategy('oceanBase'), null)
  assert.equal(selectOceanBasePanelStrategy('tidb'), null)
})

test('does not route ClickHouse materialized-view lineage through another engine', () => {
  assert.equal(selectChLineagePanelStrategy('clickHouse')?.id, 'clickHouse')
  assert.equal(selectChLineagePanelStrategy('openGauss'), null)
})

test('keeps TiDB operational query order and byte-unit interpretation', () => {
  const strategy = selectTidbPanelStrategy('tidb')!
  assert.deepEqual([
    strategy.versionSql,
    strategy.clusterSql.replace(/\s+/g, ' ').trim(),
    strategy.hotspotSql.replace(/\s+/g, ' ').trim(),
    strategy.tikvSql.replace(/\s+/g, ' ').trim(),
    strategy.variablesSql,
    strategy.txnModeSql,
    strategy.safePointSql,
    strategy.ddlJobsSql,
  ], [
    'SELECT tidb_version()',
    'SELECT TYPE, INSTANCE, STATUS_ADDRESS, VERSION, START_TIME, UPTIME, SERVER_ID FROM INFORMATION_SCHEMA.CLUSTER_INFO ORDER BY TYPE, INSTANCE',
    'SELECT TABLE_ID, INDEX_ID, DB_NAME, TABLE_NAME, INDEX_NAME, REGION_ID, MAX_HOT_DEGREE, REGION_COUNT, FLOW_BYTES, TYPE FROM INFORMATION_SCHEMA.TIDB_HOT_REGIONS ORDER BY MAX_HOT_DEGREE DESC LIMIT 30',
    'SELECT STORE_ID, ADDRESS, STORE_STATE_NAME, LEADER_COUNT, REGION_COUNT, CAPACITY, AVAILABLE FROM INFORMATION_SCHEMA.TIKV_STORE_STATUS ORDER BY STORE_ID',
    "SHOW VARIABLES LIKE 'tidb_%gc%'",
    'SELECT @@tidb_txn_mode',
    "SELECT variable_value FROM mysql.tidb WHERE variable_name = 'tikv_gc_safe_point'",
    'ADMIN SHOW DDL JOBS 20',
  ])
  assert.equal(strategy.version('Release Version: 7.5.1'), '7.5.1')
  assert.equal(strategy.stores([['1', 'store-1', 'Up', '4', '9', '100GiB', '25GiB']])[0].usedPct, '75.0%')
  assert.equal(strategy.txnInfo({ tidb_gc_life_time: '10m' }, 'pessimistic', 'sp').gcLifeTime, '10m')
})

test('keeps OceanBase version fallback and product-specific metadata queries', () => {
  const strategy = selectOceanBasePanelStrategy('oceanBase')!
  assert.equal(strategy.versionSql, 'SELECT ob_version()')
  assert.equal(strategy.fallbackVersionSql, 'SELECT version()')
  assert.match(strategy.zoneSql, /FROM oceanbase\.DBA_OB_SERVERS s[\s\S]*LEFT JOIN oceanbase\.GV\$OB_SERVERS g/)
  assert.match(strategy.tenantSql, /FROM oceanbase\.DBA_OB_TENANTS t[\s\S]*FROM oceanbase\.DBA_OB_UNITS/)
  assert.match(strategy.compactionSql, /FROM oceanbase\.DBA_OB_MAJOR_COMPACTION/)
  assert.match(strategy.topSqlSql, /FROM oceanbase\.GV\$OB_SQL_AUDIT/)
  assert.equal(strategy.mapCompaction(undefined), null)
  assert.equal(strategy.mapCompaction([null, null])?.is_error, 'NO')
})

test('preserves ClickHouse optional-query mappings and safely quotes kill query ids', () => {
  const strategy = selectClickHousePanelStrategy('clickHouse')!
  assert.match(strategy.partsSql, /FROM system\.parts/)
  assert.match(strategy.mergesSql, /num_parts/)
  assert.match(strategy.mutationsSql, /latest_fail_reason/)
  assert.match(strategy.clustersSql, /FROM system\.clusters/)
  assert.match(strategy.replicasSql, /FROM system\.replicas/)
  assert.match(strategy.slowQueriesSql, /type = 'QueryFinish'/)
  assert.match(strategy.processesSql, /FROM system\.processes/)
  assert.equal(strategy.killQuerySql("q'1"), "KILL QUERY WHERE query_id = 'q''1'")
  assert.equal(strategy.mapMutations([['db', 't', 'm', 'ALTER', '1', '4', '2', '', 'now']])[0].isDone, true)
  assert.equal(strategy.mapClusters([['c', '1', '1', '2', 'host', '127.0.0.1', '9000', '1', 'default']])[0].isLocal, true)
})

test('preserves openGauss index-advice escaping and named-column result interpretation', () => {
  const strategy = selectOgIndexAdvisePanelStrategy('openGauss')!
  assert.equal(strategy.buildSql("SELECT 'x'"), "SELECT * FROM gs_index_advise('SELECT ''x''')")
  assert.deepEqual(
    strategy.mapResult(['column', 'schema', 'table'], [['id', 'public', 'orders']]),
    [{ schema: 'public', table: 'orders', column: 'id' }],
  )
  assert.match(selectOgDbePerfPanelStrategy('openGauss')!.availabilitySql, /dbe_perf\.statement LIMIT 0/)
  assert.match(selectOgSecurityPanelStrategy('openGauss')!.encryptTablesSql, /attkvtype IS NOT NULL/)
})

test('preserves Kingbase preferred catalog queries, PostgreSQL fallbacks, and audit log mapping', () => {
  const monitor = selectKbMonitorPanelStrategy('kingBase')!
  assert.deepEqual(monitor.databaseSizeSql, [
    'SELECT sys_size_pretty(sys_database_size(current_database()))',
    'SELECT pg_size_pretty(pg_database_size(current_database()))',
  ])
  assert.match(monitor.databaseStatsSql[0], /FROM sys_stat_database/)
  assert.match(monitor.databaseStatsSql[1], /FROM pg_stat_database/)
  assert.match(monitor.sessionsSql[0], /FROM sys_stat_activity/)
  assert.match(monitor.sessionsSql[1], /FROM pg_stat_activity/)
  assert.equal(monitor.mapOverview('KES', 'on', 'UTF8', '200', '12', '4 MB', '2 days', 'ok').compatMode, 'Oracle 兼容模式')

  const audit = selectKbAuditPanelStrategy('kingBase')!
  assert.equal(audit.auditKeys.length, 9)
  assert.equal(audit.configSql('pgaudit.log'), "SELECT setting FROM pg_settings WHERE name = 'pgaudit.log'")
  assert.match(audit.logsSql, /FROM pgaudit\.log_view/)
  assert.deepEqual(audit.mapLogs([['time', 'user', 'db', 'SELECT', 'TABLE', 'orders', 'select 1', 'READ']]), [{
    logTime: 'time', userName: 'user', dbName: 'db', commandTag: 'SELECT', objectType: 'TABLE',
    objectName: 'orders', statement: 'select 1', auditType: 'READ',
  }])
})
