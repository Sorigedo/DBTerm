import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { DB_TOOL_IDS, isDbToolVisible, type DbToolId } from './dbToolsCatalogStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

const visibleOn: Record<DbToolId, readonly ConnType[]> = {
  dbManager: ['mysql', 'mariadb', 'tidb', 'oceanBase'],
  dataDict: ['mysql', 'postgres', 'sqlite', 'tidb', 'oceanBase', 'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'duckdb', 'sqlServer', 'oracle'],
  erDiagram: ['mysql', 'postgres', 'sqlite', 'tidb', 'oceanBase', 'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'duckdb', 'sqlServer', 'oracle'],
  fullText: ['mysql', 'mariadb', 'tidb', 'oceanBase', 'postgres', 'kingBase', 'openGauss'],
  backupRestore: ['mysql', 'mariadb', 'tidb', 'oceanBase', 'postgres', 'kingBase', 'openGauss'],
  exportCenter: ['mysql', 'postgres', 'sqlite', 'tidb', 'oceanBase', 'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'duckdb', 'sqlServer', 'oracle'],
  scheduler: ['mysql', 'mariadb', 'tidb', 'oceanBase'],
  binlogFb: ['mysql', 'mariadb'],
  onlineDdl: ['mysql', 'mariadb'],
  galera: ['mariadb'],
  timeravel: ['mariadb'],
  optimizer: ['mariadb'],
  maxScale: ['mariadb'],
  mariaPhysical: ['mariadb'],
  pgMaintenance: ['postgres', 'kingBase', 'openGauss'],
  pgReplication: ['postgres', 'kingBase', 'openGauss'],
  pgAdvanced: ['postgres', 'kingBase', 'openGauss'],
  pgPartition: ['postgres', 'kingBase', 'openGauss'],
  pgRoles: ['postgres', 'kingBase', 'openGauss'],
  pgFdw: ['postgres', 'kingBase', 'openGauss'],
  pgPartman: ['postgres', 'kingBase', 'openGauss'],
  pgBouncer: ['postgres', 'kingBase', 'openGauss'],
  pgPitr: ['postgres', 'kingBase', 'openGauss'],
  configCompare: ['postgres', 'kingBase', 'openGauss'],
  pgVector: ['postgres', 'kingBase', 'openGauss'],
  kbMonitor: ['kingBase'],
  kbAudit: ['kingBase'],
  ogDbePerf: ['openGauss'],
  ogSecurity: ['openGauss'],
  ogIndexAdvise: ['openGauss'],
  tidb: ['tidb'],
  oceanBase: ['oceanBase'],
  clickHouse: ['clickHouse'],
  chLineage: ['clickHouse'],
  redisTools: ['redis'],
  mssqlIndexFrag: ['sqlServer'],
  mssqlAgentJobs: ['sqlServer'],
  mssqlWaitStats: ['sqlServer'],
  mssqlBackup: ['sqlServer'],
  mssqlPitr: ['sqlServer'],
}

test('declares every catalog tool in the frozen visibility matrix', () => {
  assert.deepEqual(DB_TOOL_IDS, Object.keys(visibleOn))
})

test('preserves visibility for every tool across every ConnType', () => {
  for (const connType of connTypes) {
    for (const tool of DB_TOOL_IDS) {
      assert.equal(isDbToolVisible(connType, tool), visibleOn[tool].includes(connType), `${tool} on ${connType}`)
    }
  }
})
