import type { ConnType } from '../../types'
import { dialectFamily, qid } from '../../utils/sqlDialect.ts'

export interface RoutineWizardParam {
  name: string
  type: string
  length: string
  mode: 'IN' | 'OUT' | 'INOUT'
}

export interface RoutineWizardOptions {
  connType: ConnType
  kind: 'function' | 'procedure'
  name: string
  params: RoutineWizardParam[]
  retType: string
  retLen: string
  deterministic: boolean
  dataAccess: string
  sqlSecurity: '' | 'DEFINER' | 'INVOKER'
}

const MYSQL_TYPES = [
  'TINYINT', 'SMALLINT', 'MEDIUMINT', 'INT', 'BIGINT', 'DECIMAL', 'FLOAT', 'DOUBLE', 'BIT', 'BOOLEAN',
  'CHAR', 'VARCHAR', 'TINYTEXT', 'TEXT', 'MEDIUMTEXT', 'LONGTEXT', 'ENUM', 'SET',
  'BINARY', 'VARBINARY', 'TINYBLOB', 'BLOB', 'MEDIUMBLOB', 'LONGBLOB',
  'DATE', 'TIME', 'DATETIME', 'TIMESTAMP', 'YEAR', 'JSON', 'GEOMETRY', 'POINT', 'LINESTRING', 'POLYGON',
]
const PG_TYPES = [
  'SMALLINT', 'INTEGER', 'BIGINT', 'DECIMAL', 'NUMERIC', 'REAL', 'DOUBLE PRECISION', 'MONEY', 'BOOLEAN',
  'CHAR', 'VARCHAR', 'TEXT', 'BYTEA', 'DATE', 'TIME', 'TIMESTAMP', 'TIMESTAMPTZ', 'INTERVAL',
  'UUID', 'JSON', 'JSONB', 'XML', 'INET', 'CIDR', 'ARRAY',
]
const SQLSERVER_TYPES = [
  'TINYINT', 'SMALLINT', 'INT', 'BIGINT', 'DECIMAL', 'NUMERIC', 'FLOAT', 'REAL', 'MONEY', 'BIT',
  'CHAR', 'VARCHAR', 'NCHAR', 'NVARCHAR', 'TEXT', 'NTEXT', 'BINARY', 'VARBINARY', 'IMAGE',
  'DATE', 'TIME', 'DATETIME', 'DATETIME2', 'SMALLDATETIME', 'DATETIMEOFFSET', 'UNIQUEIDENTIFIER', 'XML',
]
const ORACLE_TYPES = [
  'NUMBER', 'INTEGER', 'PLS_INTEGER', 'FLOAT', 'BINARY_FLOAT', 'BINARY_DOUBLE', 'BOOLEAN',
  'CHAR', 'VARCHAR2', 'NCHAR', 'NVARCHAR2', 'CLOB', 'NCLOB', 'BLOB', 'RAW', 'DATE', 'TIMESTAMP', 'ROWID',
]
const CLICKHOUSE_TYPES = [
  'Int8', 'Int16', 'Int32', 'Int64', 'UInt8', 'UInt16', 'UInt32', 'UInt64', 'Float32', 'Float64', 'Decimal', 'Bool',
  'String', 'FixedString', 'UUID', 'Date', 'DateTime', 'DateTime64',
]
const TYPES_WITH_LEN = new Set([
  'CHAR', 'VARCHAR', 'NCHAR', 'NVARCHAR', 'VARCHAR2', 'NVARCHAR2', 'FIXEDSTRING',
  'BINARY', 'VARBINARY', 'RAW', 'DECIMAL', 'NUMERIC', 'FLOAT', 'DOUBLE', 'BIT', 'NUMBER',
])

export function routineWizardTypes(connType: ConnType): string[] {
  switch (connType) {
    case 'postgres': case 'kingBase': case 'openGauss': return PG_TYPES
    case 'sqlServer': return SQLSERVER_TYPES
    case 'oracle': return ORACLE_TYPES
    case 'clickHouse': return CLICKHOUSE_TYPES
    case 'mysql': case 'mariadb': case 'tidb': case 'oceanBase':
    case 'sqlite': case 'duckdb': case 'redis': case 'mongodb': case 'local': case 'ssh':
      return MYSQL_TYPES
    default: {
      const unreachable: never = connType
      return unreachable
    }
  }
}

export function routineTypeNeedsLength(type: string): boolean {
  const base = (type || '').trim().toUpperCase().replace(/\(.*$/, '').trim()
  return TYPES_WITH_LEN.has(base) || base === 'DOUBLE PRECISION'
}

function typeWithLen(type: string, len: string): string {
  const value = (type || 'INT').trim()
  if (!routineTypeNeedsLength(value)) return value
  const normalized = len.trim().replace(/[/、]/g, ',').replace(/\s+/g, '')
  return normalized ? `${value}(${normalized})` : value
}

function buildMysqlRoutine(options: RoutineWizardOptions): string {
  const { kind, name, params, retType, retLen, deterministic, dataAccess, sqlSecurity, connType } = options
  const ref = qid(connType, name)
  const paramList = params.filter(param => param.name.trim()).map(param => {
    const decl = `${qid(connType, param.name.trim())} ${typeWithLen(param.type, param.length)}`
    return kind === 'function' ? decl : `${param.mode} ${decl}`
  }).join(', ')
  if (kind === 'procedure') return [
    `CREATE PROCEDURE ${ref}(${paramList})`, 'BEGIN', '  -- 在此编写过程体', 'END',
  ].join('\n')
  const attrs = [deterministic ? 'DETERMINISTIC' : 'NOT DETERMINISTIC']
  const access = dataAccess || (deterministic ? '' : 'READS SQL DATA')
  if (access) attrs.push(access)
  if (sqlSecurity) attrs.push(`SQL SECURITY ${sqlSecurity}`)
  return [
    `CREATE FUNCTION ${ref}(${paramList})`, `RETURNS ${typeWithLen(retType, retLen)}`,
    ...attrs, 'BEGIN', '  -- 在此编写函数体', '  RETURN 0;', 'END',
  ].join('\n')
}

function buildPostgresRoutine(options: RoutineWizardOptions): string {
  const { kind, name, params, retType, retLen, connType } = options
  const ref = qid(connType, name)
  const paramList = params.filter(param => param.name.trim()).map(param => {
    const decl = `${qid(connType, param.name.trim())} ${typeWithLen(param.type, param.length)}`
    return kind === 'function' ? decl : `${param.mode} ${decl}`
  }).join(', ')
  if (kind === 'function') return [
    `CREATE OR REPLACE FUNCTION ${ref}(${paramList})`,
    `RETURNS ${typeWithLen(retType, retLen)} AS $$`, 'BEGIN', '  -- 在此编写函数体', '  RETURN 0;', 'END;', '$$ LANGUAGE plpgsql;',
  ].join('\n')
  return [
    `CREATE OR REPLACE PROCEDURE ${ref}(${paramList})`, 'AS $$', 'BEGIN', '  -- 在此编写过程体', 'END;', '$$ LANGUAGE plpgsql;',
  ].join('\n')
}

function buildGenericFunction(options: RoutineWizardOptions): string {
  const { connType, name, params, retType, retLen } = options
  const ref = qid(connType, name)
  const paramList = params.filter(param => param.name.trim()).map(param =>
    `${qid(connType, param.name.trim())} ${typeWithLen(param.type, param.length)}`,
  ).join(', ')
  return [
    `CREATE FUNCTION ${ref}(${paramList})`, `RETURNS ${typeWithLen(retType, retLen)}`,
    'BEGIN', '  -- 在此编写函数体', '  RETURN 0;', 'END',
  ].join('\n')
}

export function buildRoutineWizardDdl(options: RoutineWizardOptions): string {
  switch (options.connType) {
    case 'postgres': case 'kingBase': case 'openGauss':
      return buildPostgresRoutine(options)
    case 'mysql': case 'mariadb': case 'tidb': case 'oceanBase':
    case 'sqlite': case 'duckdb': case 'sqlServer': case 'oracle': case 'clickHouse':
    case 'redis': case 'mongodb': case 'local': case 'ssh':
      return dialectFamily(options.connType) === 'postgres'
        ? buildPostgresRoutine(options)
        : dialectFamily(options.connType) === 'mysql'
          ? buildMysqlRoutine(options)
          : options.kind === 'function' ? buildGenericFunction(options) : [
            `CREATE PROCEDURE ${qid(options.connType, options.name)}(${options.params.filter(p => p.name.trim()).map(p => `${p.mode} ${qid(options.connType, p.name.trim())} ${typeWithLen(p.type, p.length)}`).join(', ')})`,
            'BEGIN', '  -- 在此编写过程体', 'END',
          ].join('\n')
    default: {
      const unreachable: never = options.connType
      return unreachable
    }
  }
}
