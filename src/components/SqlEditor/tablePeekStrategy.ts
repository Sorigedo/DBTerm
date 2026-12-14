import type { ConnType } from '../../types'

type RowLimitSyntax = 'limit' | 'top' | 'fetch-first'
type IdentifierQuote = 'backtick' | 'double-quote' | 'bracket'

export interface TablePeekStrategy {
  buildRecentRowsSql(tableRef: string, primaryKeys: readonly string[], limit: number): string
  buildPreviewSql(schema: string, table: string, currentSchema: string): string
}

const ROW_LIMIT_SYNTAX: Record<ConnType, RowLimitSyntax> = {
  local: 'limit',
  ssh: 'limit',
  mysql: 'limit',
  postgres: 'limit',
  sqlite: 'limit',
  redis: 'limit',
  tidb: 'limit',
  oceanBase: 'limit',
  mariadb: 'limit',
  kingBase: 'limit',
  openGauss: 'limit',
  clickHouse: 'limit',
  mongodb: 'limit',
  duckdb: 'limit',
  sqlServer: 'top',
  oracle: 'fetch-first',
}

const IDENTIFIER_QUOTE: Record<ConnType, IdentifierQuote> = {
  local: 'backtick',
  ssh: 'backtick',
  mysql: 'backtick',
  postgres: 'double-quote',
  sqlite: 'double-quote',
  redis: 'backtick',
  tidb: 'backtick',
  oceanBase: 'backtick',
  mariadb: 'backtick',
  kingBase: 'double-quote',
  openGauss: 'double-quote',
  clickHouse: 'backtick',
  mongodb: 'backtick',
  duckdb: 'double-quote',
  sqlServer: 'bracket',
  oracle: 'double-quote',
}

function quoteIdentifier(style: IdentifierQuote, identifier: string): string {
  if (style === 'bracket') return `[${identifier.replace(/]/g, ']]')}]`
  if (style === 'double-quote') return `"${identifier.replace(/"/g, '""')}"`
  return `\`${identifier.replace(/`/g, '``')}\``
}

function createStrategy(
  connType: ConnType | null,
  limitSyntax: RowLimitSyntax,
  identifierQuote: IdentifierQuote,
): TablePeekStrategy {
  return {
    buildRecentRowsSql(tableRef, primaryKeys, limit) {
      const orderBy = primaryKeys.length
        ? ` ORDER BY ${primaryKeys.map(key => `${quoteIdentifier(identifierQuote, key)} DESC`).join(', ')}`
        : ''
      if (limitSyntax === 'top') return `SELECT TOP ${limit} * FROM ${tableRef}${orderBy}`
      if (limitSyntax === 'fetch-first') return `SELECT * FROM ${tableRef}${orderBy} FETCH FIRST ${limit} ROWS ONLY`
      return `SELECT * FROM ${tableRef}${orderBy} LIMIT ${limit}`
    },
    buildPreviewSql(schema, table, currentSchema) {
      const qi = (identifier: string) =>
        connType === 'sqlServer' ? `[${identifier}]`
          : connType !== null && ['mysql', 'mariadb', 'tidb', 'oceanBase', 'clickHouse'].includes(connType) ? `\`${identifier}\``
            : `"${identifier}"`
      const tableRef = schema && schema.toLowerCase() !== currentSchema.toLowerCase()
        ? `${qi(schema)}.${qi(table)}`
        : qi(table)
      return this.buildRecentRowsSql(tableRef, [], 50)
    },
  }
}

const STRATEGIES: Record<ConnType, TablePeekStrategy> = {
  local: createStrategy('local', ROW_LIMIT_SYNTAX.local, IDENTIFIER_QUOTE.local),
  ssh: createStrategy('ssh', ROW_LIMIT_SYNTAX.ssh, IDENTIFIER_QUOTE.ssh),
  mysql: createStrategy('mysql', ROW_LIMIT_SYNTAX.mysql, IDENTIFIER_QUOTE.mysql),
  postgres: createStrategy('postgres', ROW_LIMIT_SYNTAX.postgres, IDENTIFIER_QUOTE.postgres),
  sqlite: createStrategy('sqlite', ROW_LIMIT_SYNTAX.sqlite, IDENTIFIER_QUOTE.sqlite),
  redis: createStrategy('redis', ROW_LIMIT_SYNTAX.redis, IDENTIFIER_QUOTE.redis),
  tidb: createStrategy('tidb', ROW_LIMIT_SYNTAX.tidb, IDENTIFIER_QUOTE.tidb),
  oceanBase: createStrategy('oceanBase', ROW_LIMIT_SYNTAX.oceanBase, IDENTIFIER_QUOTE.oceanBase),
  mariadb: createStrategy('mariadb', ROW_LIMIT_SYNTAX.mariadb, IDENTIFIER_QUOTE.mariadb),
  kingBase: createStrategy('kingBase', ROW_LIMIT_SYNTAX.kingBase, IDENTIFIER_QUOTE.kingBase),
  openGauss: createStrategy('openGauss', ROW_LIMIT_SYNTAX.openGauss, IDENTIFIER_QUOTE.openGauss),
  clickHouse: createStrategy('clickHouse', ROW_LIMIT_SYNTAX.clickHouse, IDENTIFIER_QUOTE.clickHouse),
  mongodb: createStrategy('mongodb', ROW_LIMIT_SYNTAX.mongodb, IDENTIFIER_QUOTE.mongodb),
  duckdb: createStrategy('duckdb', ROW_LIMIT_SYNTAX.duckdb, IDENTIFIER_QUOTE.duckdb),
  sqlServer: createStrategy('sqlServer', ROW_LIMIT_SYNTAX.sqlServer, IDENTIFIER_QUOTE.sqlServer),
  oracle: createStrategy('oracle', ROW_LIMIT_SYNTAX.oracle, IDENTIFIER_QUOTE.oracle),
}

const FALLBACK = createStrategy(null, 'limit', 'backtick')

export function selectTablePeekStrategy(connType: ConnType | string): TablePeekStrategy {
  return STRATEGIES[connType as ConnType] ?? FALLBACK
}
