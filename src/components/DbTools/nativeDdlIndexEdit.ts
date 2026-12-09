import { parseIndexKeyParts } from './indexKeyParts.ts'
import { dialectFamily, qid, tableRef } from '../../utils/sqlDialect.ts'
import type { ConnType } from '../../types'
import type { IndexSpec } from './createTableSql.ts'

interface Token { sql: string; value: string; start: number; end: number; quoted: boolean }
/** Token positions let us retain expressions and clauses verbatim instead of reprinting SQL. */
function tokens(sql: string): Token[] {
  const result: Token[] = []
  let i = 0
  while (i < sql.length) {
    const start = i, ch = sql[i]
    if (/\s/.test(ch)) { i++; continue }
    if (sql.slice(i,i+2) === '--') { i = sql.indexOf('\n',i+2); if (i < 0) break; continue }
    if (sql.slice(i,i+2) === '/*') {
      let depth = 1; i += 2
      while (i < sql.length && depth) {
        if (sql.slice(i,i+2) === '/*') { depth++; i += 2 }
        else if (sql.slice(i,i+2) === '*/') { depth--; i += 2 }
        else i++
      }
      if (depth) throw new Error('索引原始 DDL 含未闭合注释')
      continue
    }
    const dollar = sql.slice(i).match(/^\$(?:[a-zA-Z_][\w]*)?\$/)?.[0]
    if (dollar) {
      const end = sql.indexOf(dollar,i+dollar.length)
      if (end < 0) throw new Error('索引原始 DDL 含未闭合字符串')
      i = end+dollar.length
      result.push({sql:sql.slice(start,i),value:sql.slice(start,i),start,end:i,quoted:true}); continue
    }
    if (['"',"'",'[','`'].includes(ch)) {
      const close = ch === '[' ? ']' : ch
      let value = '', closed = false; i++
      while (i < sql.length) {
        if (sql[i] === close) {
          if (sql[i+1] === close) { value += close; i += 2 }
          else { i++; closed = true; break }
        } else if (ch === "'" && sql[i] === '\\') { value += sql.slice(i,i+2); i += 2 }
        else value += sql[i++]
      }
      if (!closed) throw new Error('索引原始 DDL 含未闭合标识符或字符串')
      result.push({sql:sql.slice(start,i),value,start,end:i,quoted:true}); continue
    }
    if (/[a-zA-Z_\u0080-\uffff]/.test(ch)) { i++; while (i < sql.length && /[\w$\u0080-\uffff]/.test(sql[i])) i++ }
    else i++
    result.push({sql:sql.slice(start,i),value:sql.slice(start,i),start,end:i,quoted:false})
  }
  return result
}
const keyword = (token: Token | undefined, word: string) => !!token && !token.quoted && token.value.toUpperCase() === word
const ident = (t: Token | undefined) => !!t && (t.quoted && !t.sql.startsWith("'") && !t.sql.startsWith('$') || /^[a-zA-Z_\u0080-\uffff][\w$\u0080-\uffff]*$/.test(t.sql))
interface Definition { only: boolean; cluster: string; method: string; parts: {sql: string; column: string | null}[]; suffix: string; disabled: boolean }
export function nativeDdlIndexDefinition(ddl: string, name: string): Definition | null {
  const ts = tokens(ddl)
  for (let i = 0; i < ts.length; i++) {
    if (!keyword(ts[i],'CREATE')) continue
    let j = i+1
    if (keyword(ts[j],'UNIQUE')) j++
    const cluster = keyword(ts[j],'CLUSTERED') || keyword(ts[j],'NONCLUSTERED') ? ts[j++].sql : ''
    if (!keyword(ts[j++],'INDEX')) continue
    if (keyword(ts[j],'CONCURRENTLY')) j++
    if (keyword(ts[j],'IF') && keyword(ts[j+1],'NOT') && keyword(ts[j+2],'EXISTS')) j += 3
    if (!ident(ts[j])) continue
    let indexName = ts[j++].value
    if (ts[j]?.value === '.' && ident(ts[j+1])) { indexName = ts[j+1].value; j += 2 }
    if (indexName !== name) continue
    if (!keyword(ts[j++],'ON')) return null
    const only = keyword(ts[j],'ONLY')
    if (only) j++
    if (!ident(ts[j++])) return null
    while (ts[j]?.value === '.' && ident(ts[j+1])) j += 2
    let method = ''
    if (keyword(ts[j],'USING')) { if (!ident(ts[j+1])) return null; method = ts[j+1].sql; j += 2 }
    if (ts[j]?.value !== '(') return null
    const parts: Definition['parts'] = []
    let depth = 1, begin = j+1
    for (j++; j < ts.length; j++) {
      if (!ts[j].quoted && ts[j].value === '(') depth++
      if (!ts[j].quoted && ts[j].value === ')') depth--
      if (depth === 0 || depth === 1 && !ts[j].quoted && ts[j].value === ',') {
        if (begin === j) return null
        // A leading identifier followed by '(' or '.' belongs to an expression.
        const first = ts[begin]
        const expression = ts[begin+1]?.value === '(' || ts[begin+1]?.value === '.'
        parts.push({sql:ddl.slice(first.start,ts[j].start).trim(),column:ident(first) && !expression ? first.value : null})
        begin = j+1
      }
      if (depth === 0) break
    }
    if (depth !== 0) return null
    let end = j+1
    while (end < ts.length && (ts[end].quoted || ts[end].value !== ';') && !keyword(ts[end],'GO')) end++
    if (end < ts.length && keyword(ts[end],'GO') || end === ts.length) {
      // Exported index statements normally end in ';'. An unterminated final
      // statement is also valid, but another CREATE must never become its suffix.
      if (ts.slice(j+1,end).some(t => keyword(t,'CREATE') || keyword(t,'ALTER'))) return null
    }
    const disabled = ts.some((t,k) => keyword(t,'ALTER') && keyword(ts[k+1],'INDEX') && ts[k+2]?.value === name && keyword(ts[k+3],'ON') && (() => {
      let p = k+4
      while (p < ts.length && (ts[p].quoted || ts[p].value !== ';')) { if (keyword(ts[p],'DISABLE')) return true; p++ }
      return false
    })())
    return {only,cluster,method,parts,suffix:ddl.slice(ts[j].end,ts[end]?.start ?? ddl.length).trim(),disabled}
  }
  return null
}

export function preservedNativeIndexSql(ct: ConnType, schema: string, table: string, current: IndexSpec, original: IndexSpec, ddl: string, ssSchema?: string): string[] {
  const source = nativeDdlIndexDefinition(ddl, original.name)
  if (!source) throw new Error(`无法从原始 DDL 完整读取索引 ${original.name}，该索引修改已停止`)
  const family = dialectFamily(ct)
  const suffixTokens = tokens(source.suffix)
  if (original.unique && !current.unique) {
    if (family === 'postgres' && suffixTokens.some(t=>keyword(t,'NULLS'))) throw new Error(`索引 ${original.name} 的 NULLS 属性依赖唯一索引，不能直接取消唯一性`)
    if (family === 'mssql' && suffixTokens.some((t,i)=>keyword(t,'IGNORE_DUP_KEY') && suffixTokens[i+1]?.value === '=' && keyword(suffixTokens[i+2],'ON'))) throw new Error(`索引 ${original.name} 的 IGNORE_DUP_KEY=ON 依赖唯一索引，不能直接取消唯一性`)
  }
  const sameColumns = current.columns.split(',').map(s=>s.trim()).join(',') === original.columns.split(',').map(s=>s.trim()).join(',')
  let keys: string
  if (current.keyParts) keys = parseIndexKeyParts(current.keyParts.join(', '),ct).join(', ')
  else if (sameColumns) keys = source.parts.map(p=>p.sql).join(', ')
  else {
    if (source.parts.some(p=>p.column === null)) throw new Error(`索引 ${original.name} 含表达式，无法安全替换其字段列表；可修改名称、唯一性或方法`)
    const names = current.columns.split(',').map(s=>s.trim())
    if (names.some(s=>!s)) throw new Error('索引至少需要一个字段且字段名不能为空')
    keys = names.map(name=>source.parts.find(p=>p.column === name)?.sql ?? qid(ct,name)).join(', ')
  }
  let method = source.method
  if (current.method !== original.method) {
    if (family === 'mssql') throw new Error(`SQL Server 索引 ${original.name} 不支持将存储类型改为 ${current.method}`)
    if (!['BTREE','HASH','DEFAULT'].includes(current.method)) throw new Error(`当前数据库不支持索引方法 ${current.method}`)
    method = current.method === 'DEFAULT' ? '' : current.method.toLowerCase()
  }
  const create = `CREATE ${current.unique ? 'UNIQUE ' : ''}${source.cluster ? source.cluster+' ' : ''}INDEX ${qid(ct,current.name.trim())} ON ${source.only ? 'ONLY ' : ''}${tableRef(ct,schema,table,ssSchema)}${method ? ' USING '+method : ''} (${keys})${source.suffix ? ' '+source.suffix : ''};`
  return source.disabled && family === 'mssql' ? [create, `ALTER INDEX ${qid(ct,current.name.trim())} ON ${tableRef(ct,schema,table,ssSchema)} DISABLE;`] : [create]
}
