import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectHealthCheckStrategies } from './healthCheckStrategy.ts'

test('selects supplemental checks only for the currently supported connection types', () => {
  const connTypes = [
    'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
    'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
  ] as const satisfies readonly ConnType[]
  const supported: Partial<Record<ConnType, string[]>> = {
    postgres: ['postgres'],
    kingBase: ['postgres', 'kingBase'],
    openGauss: ['postgres', 'openGauss'],
    mariadb: ['mariadb'],
    tidb: ['tidb'],
    oceanBase: ['oceanBase'],
    clickHouse: ['clickHouse'],
  }

  for (const connType of connTypes) {
    assert.deepEqual(
      selectHealthCheckStrategies(connType).map(strategy => strategy.id),
      supported[connType] ?? [],
      `unexpected health-check strategy selection for ${connType}`,
    )
  }

  for (const connType of [undefined, 'legacy-db']) {
    assert.deepEqual(
      selectHealthCheckStrategies(connType),
      [],
      `unexpected health-check strategy selection for ${connType ?? 'undefined'}`,
    )
  }
})

test('preserves the PostgreSQL public schema fallback when no schema is selected', async () => {
  const statements: string[] = []
  const [postgres] = selectHealthCheckStrategies('postgres')
  await postgres.run({
    connectionId: 'connection-id',
    schema: '',
    query: async sql => {
      statements.push(sql.replace(/\s+/g, ' ').trim())
      throw new Error('permission denied')
    },
  })

  assert.equal(
    statements[1],
    "SELECT indexrelname, relname FROM pg_stat_user_indexes WHERE idx_scan = 0 AND reltuples > 10000 AND schemaname = 'public' ORDER BY relname LIMIT 10",
  )
})

test('preserves query order and SQL for each supplemental engine strategy', async () => {
  const cases: [string, number, string[]][] = [
    ['postgres', 6, [
      'SELECT blks_hit, blks_read FROM pg_stat_database WHERE datname = current_database()',
      "SELECT indexrelname, relname FROM pg_stat_user_indexes WHERE idx_scan = 0 AND reltuples > 10000 AND schemaname = 'app' ORDER BY relname LIMIT 10",
      "SELECT COUNT(*) FROM pg_stat_activity WHERE state = 'idle in transaction' AND pid <> pg_backend_pid()",
      'SELECT temp_files, temp_bytes FROM pg_stat_database WHERE datname = current_database()',
      'SELECT slot_name FROM pg_replication_slots WHERE NOT active',
      'SELECT datname, age(datfrozenxid) FROM pg_database WHERE datallowconn ORDER BY age(datfrozenxid) DESC LIMIT 1',
    ]],
    ['mariadb', 4, [
      "SELECT COUNT(*) total, SUM(IF(ENGINE NOT IN ('InnoDB','XtraDB','Aria'), 1, 0)) non_tx FROM information_schema.TABLES WHERE TABLE_SCHEMA = 'app' AND TABLE_TYPE = 'BASE TABLE'",
      "SHOW GLOBAL STATUS WHERE Variable_name IN ('wsrep_flow_control_paused','wsrep_cluster_status','wsrep_ready')",
      "SHOW GLOBAL STATUS WHERE Variable_name IN ('Threadpool_threads','Threadpool_active_threads','Threadpool_queued')",
      "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = 'app' AND CREATE_OPTIONS LIKE '%with_system_versioning%'",
    ]],
    ['kingBase', 10, [
      'SELECT blks_hit, blks_read FROM pg_stat_database WHERE datname = current_database()',
      "SELECT indexrelname, relname FROM pg_stat_user_indexes WHERE idx_scan = 0 AND reltuples > 10000 AND schemaname = 'app' ORDER BY relname LIMIT 10",
      "SELECT COUNT(*) FROM pg_stat_activity WHERE state = 'idle in transaction' AND pid <> pg_backend_pid()",
      'SELECT temp_files, temp_bytes FROM pg_stat_database WHERE datname = current_database()',
      'SELECT slot_name FROM pg_replication_slots WHERE NOT active',
      'SELECT datname, age(datfrozenxid) FROM pg_database WHERE datallowconn ORDER BY age(datfrozenxid) DESC LIMIT 1',
      "SELECT setting FROM pg_settings WHERE name = 'shared_preload_libraries'",
      'SHOW enable_oracle_compatible_syntax',
      'SELECT 1 FROM sys_stat_database LIMIT 1',
      "SELECT rolname FROM pg_roles WHERE rolname IN ('audit_admin','security_admin','sso','sao') ORDER BY rolname",
    ]],
    ['openGauss', 10, [
      'SELECT blks_hit, blks_read FROM pg_stat_database WHERE datname = current_database()',
      "SELECT indexrelname, relname FROM pg_stat_user_indexes WHERE idx_scan = 0 AND reltuples > 10000 AND schemaname = 'app' ORDER BY relname LIMIT 10",
      "SELECT COUNT(*) FROM pg_stat_activity WHERE state = 'idle in transaction' AND pid <> pg_backend_pid()",
      'SELECT temp_files, temp_bytes FROM pg_stat_database WHERE datname = current_database()',
      'SELECT slot_name FROM pg_replication_slots WHERE NOT active',
      'SELECT datname, age(datfrozenxid) FROM pg_database WHERE datallowconn ORDER BY age(datfrozenxid) DESC LIMIT 1',
      "SELECT setting FROM pg_settings WHERE name = 'enable_security_policy'",
      'SELECT 1 FROM dbe_perf.statement LIMIT 0',
      "SELECT COUNT(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_attribute a ON a.attrelid = c.oid WHERE a.attname = 'relcmprs' AND n.nspname NOT IN ('pg_catalog','information_schema') LIMIT 1",
      "SELECT rolname FROM pg_roles WHERE rolname IN ('sysadmin','security_admin','audit_admin') ORDER BY rolname",
    ]],
    ['tidb', 4, [
      'SELECT COUNT(*) FROM INFORMATION_SCHEMA.TIDB_HOT_REGIONS WHERE MAX_HOT_DEGREE > 5',
      "SELECT MAX(LEADER_COUNT), MIN(LEADER_COUNT) FROM INFORMATION_SCHEMA.TIKV_STORE_STATUS WHERE STORE_STATE_NAME = 'Up'",
      'SELECT @@tidb_gc_life_time',
      'ADMIN SHOW DDL JOBS 5',
    ]],
    ['oceanBase', 3, [
      'SELECT is_error, is_suspended, status FROM oceanbase.DBA_OB_MAJOR_COMPACTION LIMIT 1',
      "SELECT COUNT(*) FROM oceanbase.DBA_OB_SERVERS WHERE status != 'ACTIVE'",
      "SELECT COUNT(*) FROM oceanbase.DBA_OB_TENANTS WHERE status != 'NORMAL'",
    ]],
    ['clickHouse', 4, [
      "SELECT database, table, partition, countIf(active) AS parts_cnt FROM system.parts WHERE database NOT IN ('system') GROUP BY database, table, partition HAVING parts_cnt > 300 ORDER BY parts_cnt DESC LIMIT 10",
      'SELECT COUNT(*) FROM system.mutations WHERE is_done = 0',
      'SELECT COUNT(*) FROM system.replicas WHERE is_readonly = 1',
      "SELECT COUNT(*) FROM system.mutations WHERE is_done = 0 AND latest_fail_reason != ''",
    ]],
  ]

  for (const [connType, expectedCount, expectedSql] of cases) {
    const statements: string[] = []
    const strategies = selectHealthCheckStrategies(connType)
    for (const strategy of strategies) {
      await strategy.run({
        connectionId: 'connection-id',
        schema: 'app',
        query: async sql => {
          statements.push(sql.replace(/\s+/g, ' ').trim())
          throw new Error('permission denied')
        },
      })
    }
    assert.equal(statements.length, expectedCount, `${connType} query count`)
    assert.deepEqual(statements, expectedSql, `${connType} SQL and query order`)
  }
})

test('preserves health result mapping for MariaDB, KingBase, and openGauss', async () => {
  type QueryFixture = { columns: string[]; rows: (string | null)[][] } | Error
  const run = async (connType: string, strategyId: string, results: QueryFixture[]) => {
    const strategy = selectHealthCheckStrategies(connType).find(item => item.id === strategyId)
    assert.ok(strategy, `${strategyId} strategy should be selected for ${connType}`)
    let index = 0
    return strategy.run({
      connectionId: 'connection-id',
      schema: 'app',
      query: async () => {
        const result = results[index++] ?? { columns: [], rows: [] }
        if (result instanceof Error) throw result
        return result
      },
    })
  }

  const maria = await run('mariadb', 'mariadb', [
    { columns: [], rows: [['10', '4']] },
    { columns: [], rows: [['wsrep_flow_control_paused', '0.12'], ['wsrep_cluster_status', 'Primary']] },
    { columns: [], rows: [['Threadpool_threads', '10'], ['Threadpool_active_threads', '10'], ['Threadpool_queued', '6']] },
    { columns: [], rows: [['3']] },
  ])
  assert.deepEqual(maria.map(item => [item.name, item.status, item.detail, item.suggestion]), [
    ['非事务引擎表占比', 'warn', '4/10 张表使用非事务引擎（40.0%）', '非事务引擎（MyISAM 等）不支持回滚，建议评估迁移至 InnoDB/Aria'],
    ['流控暂停比例', 'error', 'wsrep_flow_control_paused=12.00% · 集群状态: Primary', '流控严重（>10%），检查慢节点或增加写入缓冲'],
    ['线程池饱和度', 'warn', '活跃/10 线程: 10，排队: 6', '有请求排队，考虑增加 thread_pool_size'],
    ['系统版本化表数量', 'ok', 'app 下有 3 张系统版本化表（历史数据持续积累）', '定期执行 DELETE HISTORY 清理过旧历史记录，避免存储膨胀'],
  ])

  const kingBase = await run('kingBase', 'kingBase', [
    { columns: [], rows: [['pgaudit']] },
    { columns: [], rows: [['on']] },
    { columns: [], rows: [] },
    { columns: [], rows: [['audit_admin'], ['security_admin']] },
  ])
  assert.deepEqual(kingBase.map(item => [item.name, item.status, item.detail]), [
    ['pgaudit 审计是否加载', 'ok', 'shared_preload_libraries 包含 pgaudit'],
    ['Oracle 兼容模式', 'ok', 'enable_oracle_compatible_syntax = on'],
    ['sys_stat_database 可用', 'ok', 'sys_* 系列监控视图可正常查询'],
    ['安全/审计角色配置', 'ok', '已发现角色: audit_admin, security_admin'],
  ])

  const openGauss = await run('openGauss', 'openGauss', [
    { columns: [], rows: [['off']] },
    new Error('permission denied'),
    { columns: [], rows: [['1']] },
    { columns: [], rows: [['security_admin']] },
  ])
  assert.deepEqual(openGauss.map(item => [item.name, item.status, item.detail]), [
    ['统一审计安全策略', 'warn', 'enable_security_policy = off'],
    ['dbe_perf 性能视图', 'warn', 'dbe_perf 不可访问（需要 monitor admin 角色或 enable_stmt_track = on）'],
    ['列存表存在', 'ok', '检测到列存表（ORIENTATION=column），适合 OLAP 大批量查询'],
    ['三权分立角色配置', 'warn', '已发现: security_admin'],
  ])
})

test('preserves health result mapping for TiDB, OceanBase, and ClickHouse', async () => {
  type QueryResult = { columns: string[]; rows: (string | null)[][] }
  const run = async (connType: string, results: QueryResult[]) => {
    const strategy = selectHealthCheckStrategies(connType)[0]
    assert.ok(strategy, `${connType} strategy should be selected`)
    let index = 0
    return strategy.run({
      connectionId: 'connection-id',
      schema: 'app',
      query: async () => results[index++] ?? { columns: [], rows: [] },
    })
  }

  const tidb = await run('tidb', [
    { columns: [], rows: [['6']] },
    { columns: [], rows: [['100', '25']] },
    { columns: [], rows: [['10m']] },
    { columns: [], rows: [[null, null, null, null, 'running']] },
  ])
  assert.deepEqual(tidb.map(item => [item.name, item.status, item.detail]), [
    ['写热点 Region', 'warn', '检测到 6 个高热度 Region（MAX_HOT_DEGREE > 5）'],
    ['TiKV Leader 均衡度', 'warn', 'Leader 数 Max/Min = 100/25（比率 4.0x）'],
    ['GC Life Time 配置', 'ok', 'tidb_gc_life_time = 10m'],
    ['在途异步 DDL Job', 'warn', '1 个 DDL Job 正在执行（大表加索引可能耗时较长）'],
  ])

  const oceanBase = await run('oceanBase', [
    { columns: [], rows: [['YES', 'NO', 'ERROR']] },
    { columns: [], rows: [['2']] },
    { columns: [], rows: [['1']] },
  ])
  assert.deepEqual(oceanBase.map(item => [item.name, item.status, item.detail]), [
    ['Major Compaction 状态', 'error', 'status=ERROR · is_error=YES · is_suspended=NO'],
    ['离线 OBServer 数量', 'error', '2 个 OBServer 状态非 ACTIVE'],
    ['异常租户', 'warn', '1 个租户状态异常'],
  ])

  const clickHouse = await run('clickHouse', [
    { columns: [], rows: [['db', 'table', 'partition', '301']] },
    { columns: [], rows: [['11']] },
    { columns: [], rows: [['1']] },
    { columns: [], rows: [['3']] },
  ])
  assert.deepEqual(clickHouse.map(item => [item.name, item.status, item.detail]), [
    ['Too Many Parts 风险', 'error', '1 个分区 Parts 数 >300：db.table[partition]=301'],
    ['进行中 Mutation', 'warn', '11 个 Mutation 执行中（ALTER UPDATE/DELETE 异步重写 Parts）'],
    ['只读副本（Keeper 失联）', 'error', '1 个副本处于只读模式（ZooKeeper/Keeper 连接断开）'],
    ['失败 Mutation', 'error', '3 个 Mutation 执行失败，请查看 system.mutations.latest_fail_reason'],
  ])
})

test('preserves PostgreSQL health item names, status thresholds, and result text', async () => {
  const results = [
    { columns: [], rows: [['990', '10']] },
    { columns: [], rows: [] },
    { columns: [], rows: [['6']] },
    { columns: [], rows: [['1', String(1100 * 1024 * 1024)]] },
    { columns: [], rows: [['inactive_slot']] },
    { columns: [], rows: [['appdb', '1600000000']] },
  ]
  let queryIndex = 0
  const [postgres] = selectHealthCheckStrategies('postgres')
  const items = await postgres.run({
    connectionId: 'connection-id',
    schema: 'app',
    query: async () => results[queryIndex++],
  })

  assert.deepEqual(items.map(item => [item.name, item.status]), [
    ['缓存命中率（Buffer Cache）', 'ok'],
    ['未使用索引（idx_scan=0）', 'ok'],
    ['idle in transaction 会话', 'error'],
    ['临时文件（work_mem 外溢）', 'error'],
    ['非活跃复制槽', 'error'],
    ['XID 回卷风险（事务年龄）', 'error'],
  ])
  assert.equal(items[0].detail, '命中: 990 / 磁盘读: 10 = 99.00%')
  assert.equal(items[2].detail, '发现 6 个 idle in transaction 会话（持有锁，阻碍 VACUUM）')
  assert.equal(items[3].detail, '已生成 1 个临时文件，合计 1100 MB')
  assert.equal(items[4].detail, '发现 1 个非活跃复制槽: inactive_slot — 会导致 WAL 文件持续积累！')
  assert.equal(items[5].detail, '库 "appdb" 最大 XID 年龄: 1,600,000,000（80.0% of 2B）')
})
