import type { ConnType } from '../../types'
import { qid, sqlStr } from '../../utils/sqlDialect.ts'

export interface UserManageRoleStrategy {
  supported: boolean
  listSql: string
  create: (roleName: string) => string
  drop: (roleName: string) => string
  grant: (roleName: string, username: string, host: string) => string
  setDefault: (roleName: string, username: string, host: string) => string
}

export interface UserManageStrategy {
  roles: UserManageRoleStrategy
}

const LIST_MARIADB_ROLES_SQL = "SELECT User FROM mysql.user WHERE is_role = 'Y' ORDER BY User"

function makeStrategy(connType: ConnType | string, rolesSupported: boolean): UserManageStrategy {
  const quoteAccount = (username: string, host: string) => `${sqlStr(username)}@${sqlStr(host)}`
  const quoteRole = (roleName: string) => qid(connType, roleName)

  return {
    roles: {
      supported: rolesSupported,
      listSql: LIST_MARIADB_ROLES_SQL,
      create: roleName => `CREATE ROLE ${quoteRole(roleName)}`,
      drop: roleName => `DROP ROLE ${quoteRole(roleName)}`,
      grant: (roleName, username, host) => `GRANT ${quoteRole(roleName)} TO ${quoteAccount(username, host)}`,
      setDefault: (roleName, username, host) => {
        const role = roleName === 'NONE' ? 'NONE' : quoteRole(roleName)
        return `SET DEFAULT ROLE ${role} FOR ${quoteAccount(username, host)}`
      },
    },
  }
}

export function selectUserManageStrategy(connType: ConnType | string): UserManageStrategy {
  switch (connType) {
    case 'mariadb':
      return makeStrategy(connType, true)
    case 'local':
    case 'ssh':
    case 'mysql':
    case 'postgres':
    case 'sqlite':
    case 'redis':
    case 'tidb':
    case 'oceanBase':
    case 'kingBase':
    case 'openGauss':
    case 'clickHouse':
    case 'mongodb':
    case 'duckdb':
    case 'sqlServer':
    case 'oracle':
    default:
      return makeStrategy(connType, false)
  }
}
