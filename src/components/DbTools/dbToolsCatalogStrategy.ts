import type { ConnType } from '../../types'

export const DB_TOOL_IDS = [
  'dbManager', 'dataDict', 'erDiagram', 'fullText', 'backupRestore', 'exportCenter',
  'scheduler', 'binlogFb', 'onlineDdl', 'galera', 'timeravel', 'optimizer',
  'maxScale', 'mariaPhysical', 'pgMaintenance', 'pgReplication', 'pgAdvanced',
  'pgPartition', 'pgRoles', 'pgFdw', 'pgPartman', 'pgBouncer', 'pgPitr',
  'configCompare', 'pgVector', 'kbMonitor', 'kbAudit', 'ogDbePerf', 'ogSecurity',
  'ogIndexAdvise', 'tidb', 'oceanBase', 'clickHouse', 'chLineage', 'redisTools',
  'mssqlIndexFrag', 'mssqlAgentJobs', 'mssqlWaitStats', 'mssqlBackup', 'mssqlPitr',
] as const

export type DbToolId = typeof DB_TOOL_IDS[number]

const SQL_DATABASES: readonly ConnType[] = [
  'mysql', 'postgres', 'sqlite', 'tidb', 'oceanBase', 'mariadb', 'kingBase',
  'openGauss', 'clickHouse', 'duckdb', 'sqlServer', 'oracle',
]
const MYSQL_FAMILY: readonly ConnType[] = ['mysql', 'mariadb', 'tidb', 'oceanBase']
const MYSQL_NATIVE: readonly ConnType[] = ['mysql', 'mariadb']
const POSTGRES_FAMILY: readonly ConnType[] = ['postgres', 'kingBase', 'openGauss']

const TOOL_CONNECTIONS: Record<DbToolId, readonly ConnType[]> = {
  dbManager: MYSQL_FAMILY,
  dataDict: SQL_DATABASES,
  erDiagram: SQL_DATABASES,
  fullText: [...MYSQL_FAMILY, ...POSTGRES_FAMILY],
  backupRestore: [...MYSQL_FAMILY, ...POSTGRES_FAMILY],
  exportCenter: SQL_DATABASES,
  scheduler: MYSQL_FAMILY,
  binlogFb: MYSQL_NATIVE,
  onlineDdl: MYSQL_NATIVE,
  galera: ['mariadb'],
  timeravel: ['mariadb'],
  optimizer: ['mariadb'],
  maxScale: ['mariadb'],
  mariaPhysical: ['mariadb'],
  pgMaintenance: POSTGRES_FAMILY,
  pgReplication: POSTGRES_FAMILY,
  pgAdvanced: POSTGRES_FAMILY,
  pgPartition: POSTGRES_FAMILY,
  pgRoles: POSTGRES_FAMILY,
  pgFdw: POSTGRES_FAMILY,
  pgPartman: POSTGRES_FAMILY,
  pgBouncer: POSTGRES_FAMILY,
  pgPitr: POSTGRES_FAMILY,
  configCompare: POSTGRES_FAMILY,
  pgVector: POSTGRES_FAMILY,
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

export function isDbToolVisible(connType: ConnType, tool: DbToolId): boolean {
  return TOOL_CONNECTIONS[tool].includes(connType)
}
