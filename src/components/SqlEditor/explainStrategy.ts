import type { ConnType } from '../../types'
import { isPgFamily } from '../../utils/sqlDialect.ts'

export function buildExplainSql(connType: ConnType, query: string): string {
  if (connType === 'sqlite') return `EXPLAIN QUERY PLAN ${query}`
  if (isPgFamily(connType)) return `EXPLAIN (FORMAT TEXT) ${query}`
  if (connType === 'oracle') {
    return `EXPLAIN PLAN FOR ${query};\nSELECT * FROM TABLE(DBMS_XPLAN.DISPLAY)`
  }
  if (connType === 'sqlServer') {
    return `SET STATISTICS PROFILE ON\n${query}\nSET STATISTICS PROFILE OFF`
  }
  if (connType === 'clickHouse') return `EXPLAIN PLAN ${query}`
  return `EXPLAIN ${query}`
}
