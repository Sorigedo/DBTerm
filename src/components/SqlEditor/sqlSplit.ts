export type SqlSplitDialect =
  | 'mysql' | 'mariadb' | 'tidb' | 'oceanBase'
  | 'postgres' | 'kingBase' | 'openGauss'
  | 'sqlServer' | 'oracle' | 'sqlite' | 'duckdb' | 'clickHouse'
  | string

// 去掉注释与空白后判断语句是否“有效”（仅注释/空白 → 无效）
export function stripSqlComments(s: string): string {
  return s
    .replace(/\/\*[\s\S]*?\*\//g, ' ')
    .replace(/--[^\n]*/g, '')
    .replace(/#[^\n]*/g, '')
    .trim()
}

function isMysqlFamily(dialect?: SqlSplitDialect) {
  return ['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(String(dialect))
}

function lineDirective(line: string, dialect?: SqlSplitDialect): { kind: 'delimiter'; value: string } | { kind: 'separator'; repeat: number } | null {
  const trimmed = line.trim()
  if (isMysqlFamily(dialect)) {
    const match = /^DELIMITER(?:\s+(\S+))?\s*$/i.exec(trimmed)
    if (match) return { kind: 'delimiter', value: match[1] || ';' }
  }
  if (dialect === 'sqlServer') {
    const match = /^GO(?:\s+(\d+))?$/i.exec(trimmed)
    if (match) return { kind: 'separator', repeat: Math.max(1, Number(match[1] ?? 1)) }
  }
  if (dialect === 'oracle' && trimmed === '/') return { kind: 'separator', repeat: 1 }
  return null
}

function startsOracleBlock(line: string) {
  const upper = line.trimStart().toUpperCase()
  return upper.startsWith('DECLARE')
    || upper.startsWith('BEGIN')
    || /^CREATE\s+(?:OR\s+REPLACE\s+)?(?:PROCEDURE|FUNCTION|TRIGGER|PACKAGE|TYPE)\b/.test(upper)
}

function pushStatement(stmts: string[], sql: string) {
  const trimmed = sql.trim()
  if (trimmed) stmts.push(trimmed)
}

// SQL 分句：忽略字符串和注释内结束符；MySQL 族支持 DELIMITER，SQL Server 支持 GO，Oracle 支持单独一行 /。
export function splitSqlStatements(sql: string, dialect?: SqlSplitDialect): string[] {
  const stmts: string[] = []
  let cur = ''
  let delimiter = ';'
  let i = 0
  const len = sql.length
  let lineStart = true
  let oracleBlock = false
  let batchStart = 0
  const dollarQuotes = ['postgres', 'kingBase', 'openGauss'].includes(String(dialect))

  while (i < len) {
    if (lineStart) {
      const lineEnd = sql.indexOf('\n', i)
      const end = lineEnd === -1 ? len : lineEnd
      const directive = lineDirective(sql.slice(i, end), dialect)
      if (directive?.kind === 'delimiter') {
        pushStatement(stmts, cur)
        cur = ''
        delimiter = directive.value
        i = lineEnd === -1 ? len : lineEnd + 1
        lineStart = true
        continue
      }
      if (directive?.kind === 'separator') {
        pushStatement(stmts, cur)
        cur = ''
        if (dialect === 'sqlServer' && directive.repeat > 1) {
          const batch = stmts.slice(batchStart)
          for (let repeat = 1; repeat < directive.repeat; repeat++) stmts.push(...batch)
        }
        batchStart = stmts.length
        oracleBlock = false
        i = lineEnd === -1 ? len : lineEnd + 1
        lineStart = true
        continue
      }
      if (dialect === 'oracle' && !stripSqlComments(cur) && startsOracleBlock(sql.slice(i, end))) {
        oracleBlock = true
      }
    }

    const ch = sql[i]
    if (ch === '-' && sql[i + 1] === '-') {
      const end = sql.indexOf('\n', i)
      cur += end === -1 ? sql.slice(i) : sql.slice(i, end + 1)
      i = end === -1 ? len : end + 1
      lineStart = true
    } else if (ch === '/' && sql[i + 1] === '*') {
      const end = sql.indexOf('*/', i + 2)
      const block = end === -1 ? sql.slice(i) : sql.slice(i, end + 2)
      cur += block
      i = end === -1 ? len : end + 2
      lineStart = block.endsWith('\n')
    } else if (dollarQuotes && ch === '$' && !/[A-Za-z0-9_$\u0080-\uffff]/.test(sql[i - 1] ?? '')
      && /^(?:\$\$|\$[A-Za-z_\u0080-\uffff][A-Za-z0-9_\u0080-\uffff]*\$)/.test(sql.slice(i))) {
      // PostgreSQL bodies are opaque: quotes, comments and semicolons inside
      // must survive until the exact same dollar tag closes the body.
      const tag = /^(?:\$\$|\$[A-Za-z_\u0080-\uffff][A-Za-z0-9_\u0080-\uffff]*\$)/.exec(sql.slice(i))![0]
      const end = sql.indexOf(tag, i + tag.length)
      const j = end === -1 ? len : end + tag.length
      cur += sql.slice(i, j)
      i = j
      lineStart = false
    } else if (ch === "'" || ch === '"' || ch === '`') {
      const q = ch
      let j = i + 1
      while (j < len) {
        if (sql[j] === '\\') { j += 2; continue }
        if (sql[j] === q && sql[j + 1] === q) { j += 2; continue }
        if (sql[j] === q) { j++; break }
        j++
      }
      const quoted = sql.slice(i, j)
      cur += quoted
      i = j
      lineStart = quoted.endsWith('\n')
    } else if (!oracleBlock && delimiter && sql.startsWith(delimiter, i)) {
      pushStatement(stmts, cur)
      cur = ''
      i += delimiter.length
      lineStart = false
    } else {
      cur += ch
      i++
      lineStart = ch === '\n'
    }
  }

  pushStatement(stmts, cur)
  return stmts
}

export function hasMysqlUserPreparedStmt(sql: string): boolean {
  return splitSqlStatements(sql, 'mysql').some(stmt => {
    const upper = stripSqlComments(stmt).trim().toUpperCase()
    return /^(PREPARE|EXECUTE|DEALLOCATE\s+PREPARE|DROP\s+PREPARE)\b/.test(upper)
  })
}

export function hasMysqlUserVariable(sql: string): boolean {
  let quote: "'" | '"' | '`' | null = null
  let lineComment = false
  let blockComment = false
  for (let i = 0; i < sql.length; i++) {
    const ch = sql[i]
    const next = sql[i + 1]
    if (lineComment) {
      if (ch === '\n') lineComment = false
      continue
    }
    if (blockComment) {
      if (ch === '*' && next === '/') { blockComment = false; i++ }
      continue
    }
    if (quote) {
      if (ch === '\\') { i++; continue }
      if (ch === quote && next === quote) { i++; continue }
      if (ch === quote) quote = null
      continue
    }
    if (ch === '-' && next === '-') { lineComment = true; i++; continue }
    if (ch === '#') { lineComment = true; continue }
    if (ch === '/' && next === '*') { blockComment = true; i++; continue }
    if (ch === "'" || ch === '"' || ch === '`') { quote = ch; continue }
    if (ch === '@') {
      const prev = sql[i - 1] ?? ''
      if (/[A-Za-z0-9_]/.test(prev)) continue
      const rest = sql.slice(i + 1)
      if (/^[A-Za-z0-9_$]+/.test(rest)) return true
    }
  }
  return false
}

export function hasMysqlDelimiterDirective(sql: string): boolean {
  return sql.split(/\r?\n/).some(line => lineDirective(line, 'mysql')?.kind === 'delimiter')
}

/** MySQL/MariaDB 专属脚本门禁（迁移脚本无法可靠自动翻译到其它方言）。 */
export function isMysqlOnlyScript(sql: string): boolean {
  // Only inspect executable SQL.  `stripSqlComments` is intentionally small
  // and does not understand quoted strings (and treats # as a comment), which
  // caused valid PostgreSQL/SQL Server text to be rejected by this guard.
  let source = ''
  let quote: "'" | '"' | '`' | null = null
  let lineComment = false
  let blockComment = false
  for (let i = 0; i < sql.length; i += 1) {
    const ch = sql[i]
    const next = sql[i + 1]
    if (lineComment) {
      if (ch === '\n') { lineComment = false; source += '\n' }
      continue
    }
    if (blockComment) {
      if (ch === '*' && next === '/') { blockComment = false; i += 1; source += '  ' }
      continue
    }
    if (quote) {
      if (ch === '\\') { i += 1; continue }
      if (ch === quote && next === quote) { i += 1; continue }
      if (ch === quote) quote = null
      continue
    }
    if (ch === '-' && next === '-') { lineComment = true; i += 1; source += '  '; continue }
    if (ch === '/' && next === '*') { blockComment = true; i += 1; source += '  '; continue }
    // MySQL # comments are only recognized at a token boundary.  This keeps
    // PostgreSQL JSON operators such as #> and #>> intact.
    if (ch === '#' && next !== '>' && next !== '<' && (i === 0 || /\s/.test(sql[i - 1]))) { lineComment = true; source += ' '; continue }
    if (ch === "'" || ch === '"') { quote = ch; source += ' '; continue }
    if (ch === '`') { source += ' ` '; continue }
    source += ch
  }
  source = source.toUpperCase()
  return /\bPREPARE\s+\w+\s+FROM\b/.test(source)
    || /\bDATABASE\s*\(\s*\)/.test(source)
    || /\bUNSIGNED\b/.test(source)
    || /`/.test(source)
}
