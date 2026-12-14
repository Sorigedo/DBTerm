import { qid, sqlStr } from '../../utils/sqlDialect.ts'

export type OnlineDdlAlgorithm = 'INSTANT' | 'INPLACE' | 'COPY'
export type OnlineDdlLock = 'NONE' | 'SHARED' | 'EXCLUSIVE'

export function supportsOnlineDdl(connType: string): boolean {
  return connType === 'mysql' || connType === 'mariadb'
}

export function onlineDdlTableQuery(schema: string): string {
  return `SELECT TABLE_NAME, ENGINE,
               TABLE_ROWS,
               ROUND(DATA_LENGTH / 1024 / 1024, 2) AS data_mb,
               ROUND(INDEX_LENGTH / 1024 / 1024, 2) AS index_mb
              FROM information_schema.TABLES
              WHERE TABLE_SCHEMA = ${sqlStr(schema)} AND TABLE_TYPE = 'BASE TABLE'
              ORDER BY DATA_LENGTH DESC
              LIMIT 50`
}

export function buildOnlineAlterSql(
  connType: string,
  schema: string,
  table: string,
  alterClause: string,
  algorithm: OnlineDdlAlgorithm,
  lock: OnlineDdlLock,
): string {
  return `ALTER TABLE ${qid(connType, schema)}.${qid(connType, table)}\n  ${alterClause.trim()},\n  ALGORITHM=${algorithm}, LOCK=${lock};`
}
