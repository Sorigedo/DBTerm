import type { ConnType } from '../../types'
import { qid } from '../../utils/sqlDialect.ts'

const MYSQL_PRIVILEGES = [
  'SELECT', 'INSERT', 'UPDATE', 'DELETE',
  'CREATE', 'DROP', 'ALTER', 'INDEX',
  'CREATE VIEW', 'SHOW VIEW', 'TRIGGER', 'EVENT',
  'EXECUTE', 'CREATE ROUTINE', 'ALTER ROUTINE', 'REFERENCES',
  'LOCK TABLES', 'CREATE TEMPORARY TABLES',
]

const POSTGRES_PRIVILEGES = ['SELECT', 'INSERT', 'UPDATE', 'DELETE', 'TRUNCATE', 'REFERENCES', 'TRIGGER']
const MYSQL_SYSTEM_USERS = new Set([
  'mysql.sys', 'mysql.session', 'mysql.infoschema', 'mariadb.sys', 'debian-sys-maint', 'healthcheck',
])

export interface UsersPanelStrategy {
  isPostgres: boolean
  isMysqlFamily: boolean
  showAccountHost: boolean
  canCreateUser: boolean
  canLockUser: boolean
  privileges: readonly string[]
  isSystemUser: (name: string) => boolean
  createUserHost: (host: string) => string
  buildGrantTarget: (connType: ConnType | string, database: string, table: string) => string
  buildGrantAccount: (connType: ConnType | string, username: string, host: string) => string
  buildGrantPreview: (
    connType: ConnType | string,
    args: { privilege: string; database: string; table: string; username: string; host: string; withGrant: boolean },
  ) => string
}

function buildGrantTarget(connType: ConnType | string, database: string, table: string, isPostgres: boolean): string {
  const db = database.trim()
  const tbl = table.trim()
  if (isPostgres) {
    const schema = !db || db === '*' ? 'public' : db
    if (!tbl || tbl === '*') return `ALL TABLES IN SCHEMA ${qid(connType, schema)}`
    return `${qid(connType, schema)}.${qid(connType, tbl)}`
  }
  if (!db || db === '*') return '*.*'
  if (!tbl || tbl === '*') return `${qid(connType, db)}.*`
  return `${qid(connType, db)}.${qid(connType, tbl)}`
}

function makeStrategy(isPostgres: boolean, isMysqlFamily: boolean): UsersPanelStrategy {
  const buildGrantAccount = (connType: ConnType | string, username: string, host: string) => isPostgres
    ? qid(connType, username)
    : `'${username}'@'${host}'`
  const strategy: UsersPanelStrategy = {
    isPostgres,
    isMysqlFamily,
    showAccountHost: !isPostgres,
    canCreateUser: isPostgres || isMysqlFamily,
    canLockUser: isMysqlFamily,
    privileges: isPostgres ? POSTGRES_PRIVILEGES : MYSQL_PRIVILEGES,
    isSystemUser: name => {
      const normalized = name.toLowerCase()
      return isPostgres ? normalized.startsWith('pg_') : MYSQL_SYSTEM_USERS.has(normalized)
    },
    createUserHost: host => isPostgres ? '%' : host.trim() || '%',
    buildGrantTarget: (connType, database, table) => buildGrantTarget(connType, database, table, isPostgres),
    buildGrantAccount,
    buildGrantPreview: (connType, args) => {
      const target = buildGrantTarget(connType, args.database, args.table, isPostgres)
      const account = buildGrantAccount(connType, args.username, args.host)
      return `GRANT ${args.privilege} ON ${target} TO ${account}${args.withGrant ? ' WITH GRANT OPTION' : ''}`
    },
  }
  return strategy
}

const MYSQL_FAMILY_STRATEGY = makeStrategy(false, true)
const POSTGRES_FAMILY_STRATEGY = makeStrategy(true, false)
const FALLBACK_STRATEGY = makeStrategy(false, false)

export function selectUsersPanelStrategy(connType: ConnType | string): UsersPanelStrategy {
  switch (connType) {
    case 'mysql':
    case 'mariadb':
    case 'tidb':
    case 'oceanBase':
      return MYSQL_FAMILY_STRATEGY
    case 'postgres':
    case 'kingBase':
    case 'openGauss':
      return POSTGRES_FAMILY_STRATEGY
    case 'local':
    case 'ssh':
    case 'sqlite':
    case 'redis':
    case 'clickHouse':
    case 'mongodb':
    case 'duckdb':
    case 'sqlServer':
    case 'oracle':
    default:
      return FALLBACK_STRATEGY
  }
}
