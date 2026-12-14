import type { ConnType } from '../../types'
import type { ObjType } from '../../stores/objectDraftStore'
import { qid, tableRef } from '../../utils/sqlDialect.ts'

export interface ObjectEditorStrategy {
  readonly connType: ConnType
  viewDataPreview(schema: string, name: string): string
  routineInvocationSnippet(
    objType: Exclude<ObjType, 'view'>,
    schema: string,
    name: string,
    params: readonly { mode: string; name: string; type: string }[],
  ): string
  objectDeleteSql(objType: ObjType, name: string): string | null
}

function createStrategy(connType: ConnType): ObjectEditorStrategy {
  return {
    connType,
    viewDataPreview(schema, name) {
      const ref = tableRef(connType, schema, name)
      switch (connType) {
        case 'sqlServer':
          return `SELECT TOP 100 * FROM ${ref};`
        case 'oracle':
          return `SELECT * FROM ${ref} FETCH FIRST 100 ROWS ONLY;`
        case 'mysql':
        case 'postgres':
        case 'sqlite':
        case 'redis':
        case 'tidb':
        case 'oceanBase':
        case 'mariadb':
        case 'kingBase':
        case 'openGauss':
        case 'clickHouse':
        case 'mongodb':
        case 'duckdb':
        case 'local':
        case 'ssh':
          return `SELECT * FROM ${ref} LIMIT 100;`
        default: {
          const unreachable: never = connType
          return unreachable
        }
      }
    },
    routineInvocationSnippet(objType, schema, name, params) {
      const ref = tableRef(connType, schema, name)
      const args = params.map((param) => param.mode === 'OUT'
        ? `@_out_${param.name}`
        : `\${/* ${param.name} ${param.type} */}`).join(', ')
      if (objType === 'function') {
        return connType === 'oracle'
          ? `SELECT ${ref}(${args}) AS 返回值 FROM DUAL;`
          : `SELECT ${ref}(${args}) AS 返回值;`
      }
      if (connType === 'oracle') return `BEGIN\n  ${ref}(${args});\nEND;`
      if (connType === 'sqlServer') return `EXEC ${ref} ${args};`
      return `CALL ${ref}(${args});`
    },
    objectDeleteSql(objType, name) {
      switch (connType) {
        case 'sqlite':
          return objType === 'view' ? `DROP VIEW IF EXISTS ${qid(connType, name)}` : null
        case 'mysql':
        case 'postgres':
        case 'redis':
        case 'tidb':
        case 'oceanBase':
        case 'mariadb':
        case 'kingBase':
        case 'openGauss':
        case 'clickHouse':
        case 'mongodb':
        case 'duckdb':
        case 'sqlServer':
        case 'oracle':
        case 'local':
        case 'ssh':
          return null
        default: {
          const unreachable: never = connType
          return unreachable
        }
      }
    },
  }
}

export function selectObjectEditorStrategy(connType: ConnType): ObjectEditorStrategy {
  switch (connType) {
    case 'mysql':
    case 'postgres':
    case 'sqlite':
    case 'redis':
    case 'tidb':
    case 'oceanBase':
    case 'mariadb':
    case 'kingBase':
    case 'openGauss':
    case 'clickHouse':
    case 'mongodb':
    case 'duckdb':
    case 'sqlServer':
    case 'oracle':
    case 'local':
    case 'ssh':
      return createStrategy(connType)
    default: {
      const unreachable: never = connType
      return unreachable
    }
  }
}
