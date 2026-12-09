/** Editable foreign keys retain metadata which is not exposed by the form. */
export interface ForeignKeySpec {
  _id: string
  name: string
  localCols: string
  refTable: string
  refCols: string
  onDelete: string
  onUpdate: string
  refSchema?: string
  matchClause?: string
  extraClause?: string
  notTrusted?: boolean
  notForReplication?: boolean
  isDisabled?: boolean
}
interface Rows { columns: string[]; rows: (string | number | boolean | null)[][] }
const literal = (s: string) => `'${s.replace(/'/g, "''")}'`
const isMysql = (ct: string) => ['mysql','mariadb','tidb','oceanBase'].includes(ct)
const isPg = (ct: string) => ['postgres','postgresql','kingBase','openGauss'].includes(ct)
const isMs = (ct: string) => ct === 'mssql' || ct === 'sqlserver' || ct === 'sqlServer'
const action = (s: string) => (s || 'NO ACTION').replace(/_/g, ' ').toUpperCase()
const identifier = '(?:`(?:``|[^`])+`|"(?:""|[^"])+"|\\[(?:\\]\\]|[^\\]])+\\]|[^\\s(),.]+)'
const unquote = (s: string) => s[0] === '`' ? s.slice(1,-1).replace(/``/g,'`') : s[0] === '"' ? s.slice(1,-1).replace(/""/g,'"') : s[0] === '[' ? s.slice(1,-1).replace(/\]\]/g,']') : s
// Split DDL lists only outside strings, identifiers, and nested parentheses.
function splitList(text: string, stopAtClosing = false): string[] {
  const parts: string[] = []
  let quote = '', depth = 0, start = 0
  for (let i = 0; i < text.length; i++) {
    const c = text[i]
    if (quote) {
      if (c === quote) { if (text[i+1] === quote) i++; else quote = '' }
      else if (c === '\\' && quote === "'") i++
    } else if (c === '`' || c === '"' || c === "'" || c === '[') quote = c === '[' ? ']' : c
    else if (c === '(') depth++
    else if (c === ')') {
      if (stopAtClosing && depth === 0) { parts.push(text.slice(start,i).trim()); return parts }
      depth--
    }
    else if (c === ',' && depth === 0) { parts.push(text.slice(start,i).trim()); start = i+1 }
  }
  parts.push(text.slice(start).trim())
  return parts
}
const columnNames = (s: string) => splitList(s).map(c => unquote(c.trim()))
const displayColumn = (name: string) => /[,\s()\[\]`"']/.test(name) ? '"' + name.replace(/"/g,'""') + '"' : name

export function parseMysqlForeignKeys(ddl: string): ForeignKeySpec[] {
  const start = ddl.indexOf('(')
  if (start < 0 || ddl.lastIndexOf(')') < start) throw new Error('无法解析表定义中的外键')
  const pattern = new RegExp(`^CONSTRAINT\\s+(${identifier})\\s+FOREIGN\\s+KEY(?:\\s+${identifier})?\\s*\\((.*?)\\)\\s+REFERENCES\\s+(${identifier})(?:\\s*\\.\\s*(${identifier}))?\\s*\\((.*?)\\)([\\s\\S]*)$`, 'i')
  return splitList(ddl.slice(start+1), true).filter(part => /^CONSTRAINT\s+[\s\S]*?\sFOREIGN\s+KEY\b/i.test(part)).map((part, i) => {
    const m = part.match(pattern)
    if (!m) throw new Error('无法完整解析外键定义，请检查原始 DDL')
    const tail = m[6]
    const readAction = (kind: string) => tail.match(new RegExp(`ON\\s+${kind}\\s+(RESTRICT|CASCADE|SET\\s+NULL|NO\\s+ACTION|SET\\s+DEFAULT)`, 'i'))?.[1].toUpperCase().replace(/\s+/g,' ') || 'RESTRICT'
    const remainder = tail.replace(/ON\s+(DELETE|UPDATE)\s+(RESTRICT|CASCADE|SET\s+NULL|NO\s+ACTION|SET\s+DEFAULT)/gi,'').trim()
    const matchClause = remainder.match(/MATCH\s+(FULL|PARTIAL|SIMPLE)/i)?.[0]
    return { _id: `foreign-key-${i}-${unquote(m[1])}`, name: unquote(m[1]), localCols: columnNames(m[2]).map(displayColumn).join(', '), refSchema: m[4] ? unquote(m[3]) : undefined, refTable: unquote(m[4] || m[3]), refCols: columnNames(m[5]).map(displayColumn).join(', '), onDelete: readAction('DELETE'), onUpdate: readAction('UPDATE'), matchClause, extraClause: remainder.replace(/MATCH\s+(FULL|PARTIAL|SIMPLE)/i,'').trim() || undefined }
  })
}

export function buildForeignKeyMetadataQuery(ct: string, schema: string, table: string, ssSchema?: string): string | null {
  if (isMysql(ct)) return null // Use get_table_ddl and parseMysqlForeignKeys.
  if (isPg(ct)) return `SELECT c.conname AS name,
    (SELECT array_to_json(array_agg(a.attname ORDER BY k.ord))::text FROM unnest(c.conkey) WITH ORDINALITY k(attnum,ord) JOIN pg_attribute a ON a.attrelid=c.conrelid AND a.attnum=k.attnum) AS local_cols,
    rn.nspname AS ref_schema, r.relname AS ref_table,
    (SELECT array_to_json(array_agg(a.attname ORDER BY k.ord))::text FROM unnest(c.confkey) WITH ORDINALITY k(attnum,ord) JOIN pg_attribute a ON a.attrelid=c.confrelid AND a.attnum=k.attnum) AS ref_cols,
    CASE c.confdeltype WHEN 'a' THEN 'NO ACTION' WHEN 'r' THEN 'RESTRICT' WHEN 'c' THEN 'CASCADE' WHEN 'n' THEN 'SET NULL' WHEN 'd' THEN 'SET DEFAULT' END AS on_delete,
    CASE c.confupdtype WHEN 'a' THEN 'NO ACTION' WHEN 'r' THEN 'RESTRICT' WHEN 'c' THEN 'CASCADE' WHEN 'n' THEN 'SET NULL' WHEN 'd' THEN 'SET DEFAULT' END AS on_update,
    CASE c.confmatchtype WHEN 'f' THEN 'MATCH FULL' WHEN 'p' THEN 'MATCH PARTIAL' ELSE '' END AS match_clause,
    (CASE WHEN c.condeferrable THEN 'DEFERRABLE' ELSE 'NOT DEFERRABLE' END || CASE WHEN c.condeferred THEN ' INITIALLY DEFERRED' ELSE ' INITIALLY IMMEDIATE' END || CASE WHEN NOT c.convalidated THEN ' NOT VALID' ELSE '' END) AS extra_clause
    FROM pg_constraint c JOIN pg_class t ON t.oid=c.conrelid JOIN pg_namespace n ON n.oid=t.relnamespace JOIN pg_class r ON r.oid=c.confrelid JOIN pg_namespace rn ON rn.oid=r.relnamespace
    WHERE c.contype='f' AND n.nspname=${literal(schema)} AND t.relname=${literal(table)} ORDER BY c.conname`
  const database = '[' + schema.replace(/\]/g,']]') + ']'
  if (isMs(ct)) return `SELECT f.name AS name,
    (SELECT pc.name AS [name] FROM ${database}.sys.foreign_key_columns k JOIN ${database}.sys.columns pc ON pc.object_id=k.parent_object_id AND pc.column_id=k.parent_column_id WHERE k.constraint_object_id=f.object_id ORDER BY k.constraint_column_id FOR JSON PATH) AS local_cols,
    rs.name AS ref_schema, rt.name AS ref_table,
    (SELECT rc.name AS [name] FROM ${database}.sys.foreign_key_columns k JOIN ${database}.sys.columns rc ON rc.object_id=k.referenced_object_id AND rc.column_id=k.referenced_column_id WHERE k.constraint_object_id=f.object_id ORDER BY k.constraint_column_id FOR JSON PATH) AS ref_cols,
    f.delete_referential_action_desc AS on_delete, f.update_referential_action_desc AS on_update,
    f.is_not_trusted AS not_trusted, f.is_not_for_replication AS not_for_replication, f.is_disabled AS is_disabled
    FROM ${database}.sys.foreign_keys f JOIN ${database}.sys.tables t ON t.object_id=f.parent_object_id JOIN ${database}.sys.schemas s ON s.schema_id=t.schema_id JOIN ${database}.sys.tables rt ON rt.object_id=f.referenced_object_id JOIN ${database}.sys.schemas rs ON rs.schema_id=rt.schema_id
    WHERE s.name=${literal(ssSchema || 'dbo')} AND t.name=${literal(table)} ORDER BY f.name`
  throw new Error('当前数据库不支持独立修改外键')
}

export function parseForeignKeyRows(result: Rows): ForeignKeySpec[] {
  return result.rows.map((row,i) => {
    const data = Object.fromEntries(result.columns.map((c,j) => [c.toLowerCase(),row[j]]))
    const str = (key: string) => String(data[key] ?? '')
    const bool = (key: string) => data[key] === true || data[key] === 1 || data[key] === '1' || data[key] === 'true'
    const cols = (key: string) => {
      const parsed: unknown = JSON.parse(str(key))
      if (!Array.isArray(parsed) || !parsed.length) throw new Error('外键列元数据不完整')
      return parsed.map(v => { const name = typeof v === 'string' ? v : v?.name; if (typeof name !== 'string' || !name) throw new Error('外键列元数据无效'); return displayColumn(name) }).join(', ')
    }
    if (!str('name') || !str('ref_table') || !str('on_delete') || !str('on_update')) throw new Error('外键元数据不完整')
    return { _id: `foreign-key-${i}-${str('name')}`, name: str('name'), localCols: cols('local_cols'), refSchema: str('ref_schema') || undefined, refTable: str('ref_table'), refCols: cols('ref_cols'), onDelete: action(str('on_delete')), onUpdate: action(str('on_update')), matchClause: str('match_clause') || undefined, extraClause: str('extra_clause') || undefined, notTrusted: bool('not_trusted'), notForReplication: bool('not_for_replication'), isDisabled: bool('is_disabled') }
  })
}

export function buildForeignKeyAlterStatements(ct: string, schema: string, table: string, current: ForeignKeySpec[], original: ForeignKeySpec[], ssSchema?: string): string[] {
  const mysql = isMysql(ct), pg = isPg(ct), ms = isMs(ct)
  current = current.map(f => !f.name.trim() && !original.some(old => old._id === f._id)
    ? {...f,name:'fk_' + columnNames(f.localCols).join('_')} : f)
  if (!mysql && !pg && !ms) { if (!current.length && !original.length) return []; throw new Error('当前数据库不支持独立修改外键') }
  const quote = (s: string) => mysql ? '`' + s.replace(/`/g,'``') + '`' : ms ? '[' + s.replace(/\]/g,']]') + ']' : '"' + s.replace(/"/g,'""') + '"'
  const target = ms ? `${quote(schema)}.${quote(ssSchema || 'dbo')}.${quote(table)}` : `${quote(schema)}.${quote(table)}`
  const normalized = (f: ForeignKeySpec) => JSON.stringify({...f, _id:undefined})
  const currentIds = new Set(current.map(f => f._id))
  if (currentIds.size !== current.length || new Set(current.map(f => f.name)).size !== current.length) throw new Error('外键名称或标识重复')
  for (const f of current) {
    if (![f.name,f.localCols,f.refTable,f.refCols].every(s => s.trim())) throw new Error('外键名称、本地列、引用表及引用列不能为空')
    const local = splitList(f.localCols), remote = splitList(f.refCols)
    if (local.some(c => !c) || remote.some(c => !c) || local.length !== remote.length) throw new Error('外键本地列和引用列数量必须一致且不能为空')
    for (const a of [f.onDelete,f.onUpdate]) if (!a.trim() || !['RESTRICT','CASCADE','NO ACTION','SET NULL','SET DEFAULT'].includes(action(a))) throw new Error('无效的外键引用动作')
  }
  const removed = original.filter(old => !current.some(f => f._id === old._id && normalized(f) === normalized(old)))
  const added = current.filter(f => !original.some(old => old._id === f._id && normalized(f) === normalized(old)))
  const statements = removed.map(f => `ALTER TABLE ${target} DROP ${mysql ? 'FOREIGN KEY' : 'CONSTRAINT'} ${quote(f.name)};`)
  for (const f of added) {
    const columns = (s: string) => splitList(s).map(c => quote(unquote(c.trim()))).join(', ')
    const act = (s: string) => ms && action(s) === 'RESTRICT' ? 'NO ACTION' : action(s)
    const ref = `${f.refSchema ? quote(f.refSchema) + '.' : ''}${quote(f.refTable)}`
    statements.push(`ALTER TABLE ${target}${ms ? f.notTrusted ? ' WITH NOCHECK' : ' WITH CHECK' : ''} ADD CONSTRAINT ${quote(f.name)} FOREIGN KEY (${columns(f.localCols)}) REFERENCES ${ref} (${columns(f.refCols)})${f.matchClause ? ' ' + f.matchClause : ''} ON DELETE ${act(f.onDelete)} ON UPDATE ${act(f.onUpdate)}${ms && f.notForReplication ? ' NOT FOR REPLICATION' : ''}${f.extraClause ? ' ' + f.extraClause : ''};`)
    if (ms && f.isDisabled) statements.push(`ALTER TABLE ${target} NOCHECK CONSTRAINT ${quote(f.name)};`)
  }
  return statements
}
