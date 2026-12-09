/** SQL Server column edits use catalog DDL, never a reconstruction of column summaries. */
export interface SqlServerEditColumn {
  _id: string; name: string; baseType: string; length: string; unsigned: boolean
  nullable: boolean; primaryKey: boolean; autoIncrement: boolean
  defaultType: 'none' | 'null' | 'empty' | 'timestamp' | 'timestamp_update' | 'zero' | 'custom'
  defaultValue: string; comment: string; collation?: string; commentExists?: boolean
}
interface Token { text: string; start: number; end: number }
const q = (value: string) => `[${value.replace(/\]/g, ']]')}]`
const str = (value: string) => `N'${value.replace(/'/g, "''")}'`
const keyword = (token: Token | undefined, word: string) => token?.text.toUpperCase() === word

// Groups, quoted identifiers and strings remain opaque. Commas inside them are never separators.
function tokens(sql: string): Token[] {
  const out: Token[] = []
  let i = 0
  function quoted(end: string) {
    i++
    while (i < sql.length) {
      if (sql[i++] === end) {
        if (sql[i] === end) i++
        else return
      }
    }
    throw new Error('原始字段定义的引号不完整')
  }
  function group() {
    i++
    while (i < sql.length) {
      if (sql[i] === '[') quoted(']')
      else if (sql[i] === "'" || sql[i] === '"') quoted(sql[i])
      else if (sql[i] === '(') group()
      else if (sql[i++] === ')') return
    }
    throw new Error('原始字段定义的括号不完整')
  }
  while (i < sql.length) {
    if (/\s/.test(sql[i])) { i++; continue }
    if (sql.startsWith('--', i)) { while (i < sql.length && sql[i] !== '\n') i++; continue }
    if (sql.startsWith('/*', i)) {
      const end = sql.indexOf('*/', i + 2)
      if (end < 0) throw new Error('原始字段定义的注释不完整')
      i = end + 2; continue
    }
    const start = i
    if (sql[i] === '[') quoted(']')
    else if (sql[i] === "'" || sql[i] === '"') quoted(sql[i])
    else if (sql[i] === '(') group()
    else if (/[.,;=]/.test(sql[i])) i++
    else { while (i < sql.length && !/[\s[('".,;=)]/.test(sql[i])) i++; if(i === start) i++ }
    out.push({text:sql.slice(start,i),start,end:i})
  }
  return out
}
const identifier = (value: string) => value.startsWith('[') ? value.slice(1,-1).replace(/\]\]/g,']') : value
interface Definition {
  computed: boolean; identity: boolean; typeSql: string; collation: string; sparse: boolean; filestream: boolean
  defaultName: string; defaultSql: string; unknown: boolean
}
interface PrimaryKey {
  name: string; clustered: boolean; keys: Array<{name:string;descending:boolean}>; options: string; placement: string; disabled: boolean
}
function definition(ddl: string, name: string): Definition {
  const all = tokens(ddl)
  const table = all.findIndex((t,i) => keyword(t,'TABLE') && keyword(all[i-1],'CREATE'))
  const body = all.slice(table + 1).find(t => t.text.startsWith('('))
  if (table < 0 || !body) throw new Error(`无法读取字段「${name}」的原始完整定义，请重新加载表结构`)
  const inner = body.text.slice(1,-1)
  const parts = tokens(inner)
  let start = 0
  for (let end = 0; end <= parts.length; end++) {
    if (end < parts.length && parts[end].text !== ',') continue
    const ts = parts.slice(start,end); start = end + 1
    if (!ts[0] || !ts[0].text.startsWith('[') || identifier(ts[0].text) !== name) continue
    if (keyword(ts[1],'AS')) return {computed:true,identity:false,typeSql:'',collation:'',sparse:false,filestream:false,defaultName:'',defaultSql:'',unknown:false}
    let i = 2
    if (ts[i]?.text === '.') i += 2 // Schema-qualified user type.
    if (ts[i]?.text.startsWith('(')) i++
    const typeSql = inner.slice(ts[1].start,ts[i-1].end)
    let identity = false
    let collation = '', defaultName = '', defaultSql = '', sparse = false, filestream = false, unknown = false
    while (i < ts.length) {
      const word = ts[i].text.toUpperCase()
      if (word === 'COLLATE' && ts[i+1]) { collation = ts[i+1].text; i += 2 }
      else if (word === 'SPARSE') { sparse = true; i++ }
      else if (word === 'FILESTREAM') { filestream = true; i++ }
      else if (word === 'IDENTITY' && ts[i+1]?.text.startsWith('(')) { identity = true; i += 2 }
      else if (word === 'NOT' && keyword(ts[i+1],'FOR') && keyword(ts[i+2],'REPLICATION')) i += 3
      else if (word === 'NOT' && keyword(ts[i+1],'NULL')) i += 2
      else if (word === 'NULL' || word === 'ROWGUIDCOL') i++
      else if (word === 'CONSTRAINT' && ts[i+1] && keyword(ts[i+2],'DEFAULT')) { defaultName = identifier(ts[i+1].text); i += 2 }
      else if (word === 'DEFAULT' && ts[i+1]) { defaultSql = inner.slice(ts[i+1].start,ts[ts.length-1].end).trim(); i = ts.length }
      else { unknown = true; i++ }
    }
    return {computed:false,identity,typeSql,collation,sparse,filestream,defaultName,defaultSql,unknown}
  }
  throw new Error(`无法读取字段「${name}」的原始完整定义，请重新加载表结构`)
}
function primaryKey(ddl: string): PrimaryKey | undefined {
  const all=tokens(ddl)
  const table=all.findIndex((t,i)=>keyword(t,'TABLE')&&keyword(all[i-1],'CREATE'))
  const body=all.slice(table+1).find(t=>t.text.startsWith('('))
  if(table<0||!body) throw new Error('无法读取原始主键完整定义，请重新加载表结构')
  const inner=body.text.slice(1,-1), ts=tokens(inner)
  let start=0
  for(let end=0;end<=ts.length;end++) {
    if(end<ts.length&&ts[end].text!==',') continue
    const part=ts.slice(start,end); start=end+1
    const at=part.findIndex((t,i)=>keyword(t,'PRIMARY')&&keyword(part[i+1],'KEY'))
    if(at<0) continue
    if(!keyword(part[0],'CONSTRAINT')||!part[1]) throw new Error('SQL Server 主键约束名称不可读，无法安全编辑')
    const name=identifier(part[1].text)
    const kind=part.slice(at+2).find(t=>keyword(t,'CLUSTERED')||keyword(t,'NONCLUSTERED'))
    if(!kind) throw new Error(`主键「${name}」聚集类型不可读`)
    const keyToken=part.slice(at+2).find(t=>t.text.startsWith('('))
    if(!keyToken) throw new Error(`主键「${name}」的键列表不可读`)
    const keyTokens=tokens(keyToken.text.slice(1,-1)), keys:Array<{name:string;descending:boolean}>=[]
    for(let i=0;i<keyTokens.length;) {
      if(keyTokens[i].text===','){i++;continue}
      if(!keyTokens[i].text.startsWith('[')) throw new Error(`主键「${name}」包含无法编辑的表达式键`)
      const keyName=identifier(keyTokens[i++].text)
      const descending=keyword(keyTokens[i],'DESC')
      if(keyword(keyTokens[i],'ASC')||descending)i++
      keys.push({name:keyName,descending})
    }
    const optionAt=part.findIndex(t=>keyword(t,'WITH'))
    if(optionAt<0||!part[optionAt+1]?.text.startsWith('(')) throw new Error(`主键「${name}」索引选项不可读`)
    const options=part[optionAt+1].text
    const onAt=part.findIndex(t=>keyword(t,'ON'))
    const placement=onAt<0?'':` ON ${inner.slice(part[onAt+1].start,part[part.length-1].end).trim()}`
    const disabled=all.some((t,i)=> {
      if(!keyword(t,'ALTER')||!keyword(all[i+1],'INDEX')||identifier(all[i+2]?.text||'')!==name) return false
      let end=i+3
      while(end<all.length&&all[end].text!==';') end++
      return all.slice(i+3,end).some(t=>keyword(t,'DISABLE'))
    })
    return {name,clustered:keyword(kind,'CLUSTERED'),keys,options,placement,disabled}
  }
  return undefined
}
function renderPrimary(pk: PrimaryKey, keys:Array<{name:string;descending:boolean}>, ref:string):string[] {
  const columns=keys.map(k=>`${q(k.name)} ${k.descending?'DESC':'ASC'}`).join(', ')
  if(!columns) throw new Error('主键至少需要一个键字段')
  const kind=pk.clustered?'CLUSTERED':'NONCLUSTERED'
  const stmt=`ALTER TABLE ${ref} ADD CONSTRAINT ${q(pk.name)} PRIMARY KEY ${kind} (${columns})${pk.options ? ` WITH ${pk.options}` : ''}${pk.placement};`
  return [stmt,...(pk.disabled?[`ALTER INDEX ${q(pk.name)} ON ${ref} DISABLE;`]:[])]
}
function typeSql(c: SqlServerEditColumn): string {
  // Type/length are SQL syntax, so only accept identifiers and numeric/MAX arguments.
  if (!/^(?:[A-Za-z_][\w]*|\[(?:[^\]]|\]\])+\])(?:\.(?:[A-Za-z_][\w]*|\[(?:[^\]]|\]\])+\]))?$/.test(c.baseType.trim()))
    throw new Error(`字段「${c.name}」的类型无效`)
  if (c.length.trim() && !/^(?:max|\d+(?:\s*,\s*\d+)?)$/i.test(c.length.trim())) throw new Error(`字段「${c.name}」的长度或精度无效`)
  return c.baseType.trim() + (c.length.trim() ? `(${c.length.trim()})` : '')
}
function defaultSql(c: SqlServerEditColumn): string {
  switch (c.defaultType) {
    case 'none': return ''
    case 'null': return 'NULL'
    case 'empty': return "N''"
    case 'zero': return '0'
    case 'timestamp': return 'CURRENT_TIMESTAMP'
    case 'timestamp_update': throw new Error('SQL Server 不支持 ON UPDATE 时间戳默认值，请使用触发器')
    case 'custom': {
      const value = c.defaultValue.trim()
      if (!value) throw new Error(`字段「${c.name}」的自定义默认值不能为空`)
      // Catalog definitions are parenthesized SQL. Plain editor strings are Unicode literals.
      if (/^\([\s\S]*\)$/.test(value) || /^(?:N?'(?:[^']|'')*'|NULL|CURRENT_TIMESTAMP|-?\d+(?:\.\d+)?|[A-Za-z_]\w*\([^;]*\))$/i.test(value)) {
        if (tokens(value).some(t => t.text === ';')) throw new Error(`字段「${c.name}」的默认值不能包含多条语句`)
        return value
      }
      return str(value)
    }
  }
}
function validateIdentity(c: SqlServerEditColumn): void {
  if (c.nullable) throw new Error(`IDENTITY 字段「${c.name}」不支持 NULL`)
  const type = c.baseType.trim().toLowerCase()
  const integral = /^(?:bigint|int|smallint|tinyint)$/.test(type)
  const decimal = /^(?:decimal|numeric)$/.test(type) && /^(?:\d+(?:\s*,\s*0)?)?$/.test(c.length.trim())
  if (!integral && !decimal) throw new Error(`IDENTITY 字段「${c.name}」的类型必须是整数或小数位为 0 的 decimal/numeric`)
  if (c.defaultType !== 'none') throw new Error(`IDENTITY 字段「${c.name}」不支持默认值约束`)
}
function newDefaultName(table: string, column: string): string {
  const name = `DF_${table}_${column}`
  let hash = 2166136261
  for(const char of name) hash = Math.imul(hash ^ char.charCodeAt(0),16777619)
  return name.slice(0,110) + '_' + (hash >>> 0).toString(16)
}

export function buildSqlServerColumnAlter(opts: {
  schema: string; ssSchema?: string; table: string; cols: SqlServerEditColumn[]
  origCols: SqlServerEditColumn[]; currentDdl: string; comment?: string; origComment?: string
}): string[] {
  const {schema,table,cols,origCols,currentDdl} = opts
  const ssSchema = opts.ssSchema || 'dbo'
  const ref = `${q(schema)}.${q(ssSchema)}.${q(table)}`
  const alter = `ALTER TABLE ${ref}`
  const statements: string[] = []
  if (cols.some(c => !c.name.trim())) throw new Error('字段名不能为空，请填写名称或使用删除按钮')
  if (!cols.length) throw new Error('至少保留一个字段')
  if (new Set(cols.map(c => c.name.trim().toLowerCase())).size !== cols.length) throw new Error('字段名不能重复')
  const existing = new Map(origCols.map(c => [c._id,c]))
  const ids = new Set(cols.map(c => c._id))
  const primaryFlagsChanged = cols.some(c => (existing.get(c._id)?.primaryKey || false) !== c.primaryKey)
    || origCols.some(c => c.primaryKey && !ids.has(c._id))
  const hasDdl = currentDdl.trim() !== ''
  if (!hasDdl && primaryFlagsChanged) throw new Error('无法读取原始主键完整定义，请重新加载表结构')
  const oldPrimary = hasDdl ? primaryKey(currentDdl) : undefined
  const originalByName = new Map(origCols.map(c => [c.name.trim(),c]))
  const oldPkIds = new Set(oldPrimary?.keys.map(k => {
    const column = originalByName.get(k.name)
    if(!column) throw new Error(`主键「${oldPrimary.name}」的字段「${k.name}」缺少原始元数据，请重新加载`)
    return column._id
  }) || origCols.filter(c=>c.primaryKey).map(c=>c._id))
  if(hasDdl && !oldPrimary && origCols.some(c=>c.primaryKey) && primaryFlagsChanged)
    throw new Error('原始主键约束完整定义不可读，请重新加载表结构')
  const desiredPkIds = new Set(cols.filter(c=>c.primaryKey).map(c=>c._id))
  const pkSetChanged = desiredPkIds.size !== oldPkIds.size || [...desiredPkIds].some(id=>!oldPkIds.has(id))
  const pkPhysicalChanged = cols.some(c=>oldPkIds.has(c._id) && (
    existing.get(c._id)?.baseType!==c.baseType || existing.get(c._id)?.length!==c.length
    || (existing.get(c._id)?.collation || '')!==(c.collation || '')
    || (existing.get(c._id)?.nullable !== (c.primaryKey ? false : c.nullable))
  ))
  const rebuildPrimary = pkSetChanged || pkPhysicalChanged
  if(rebuildPrimary && oldPkIds.size && !oldPrimary) throw new Error('无法读取原始主键完整定义，请重新加载表结构')
  const comment = (c: SqlServerEditColumn, previous: string, existed = Boolean(previous)) => {
    if ((c.comment || '') === previous) return
    const action = !c.comment ? 'drop' : existed ? 'update' : 'add'
    statements.push(`EXEC ${q(schema)}.sys.sp_${action}extendedproperty @name=N'MS_Description'${c.comment ? `, @value=${str(c.comment)}` : ''}, @level0type=N'SCHEMA', @level0name=${str(ssSchema)}, @level1type=N'TABLE', @level1name=${str(table)}, @level2type=N'COLUMN', @level2name=${str(c.name.trim())};`)
  }
  if (rebuildPrimary && oldPrimary) statements.push(`${alter} DROP CONSTRAINT ${q(oldPrimary.name)};`)
  for (const original of origCols) {
    if (ids.has(original._id)) continue
    const def = definition(currentDdl,original.name.trim())
    if (def.defaultSql) {
      if(!def.defaultName) throw new Error(`字段「${original.name}」的默认约束缺少名称，无法安全删除`)
      statements.push(`${alter} DROP CONSTRAINT ${q(def.defaultName)};`)
    }
    statements.push(`${alter} DROP COLUMN ${q(original.name.trim())};`)
  }
  // Free renamed names before ADD. A rename cycle needs temporary names to avoid collisions.
  const renamed = cols.filter(c => existing.has(c._id) && existing.get(c._id)!.name.trim() !== c.name.trim())
  const renameSources = new Map<string,string>()
  const occupied = new Set([...cols,...origCols].map(c => c.name.trim().toLowerCase()))
  if (renamed.some(c => origCols.some(o => o._id !== c._id && ids.has(o._id) && o.name.trim().toLowerCase() === c.name.trim().toLowerCase()))) {
    let counter = 0
    for (const c of renamed) {
      let temporary: string
      do { temporary = `__dbterm_${counter++}` } while (occupied.has(temporary.toLowerCase()))
      occupied.add(temporary.toLowerCase())
      const old = existing.get(c._id)!.name.trim()
      statements.push(`EXEC ${q(schema)}.sys.sp_rename ${str(`${q(ssSchema)}.${q(table)}.${q(old)}`)}, ${str(temporary)}, N'COLUMN';`)
      renameSources.set(c._id,temporary)
    }
  }
  for (const c of [...cols.filter(c => existing.has(c._id)),...cols.filter(c => !existing.has(c._id))]) {
    const original = existing.get(c._id)
    const name = c.name.trim()
    if (!original) {
      if (c.autoIncrement) validateIdentity({...c,nullable:c.primaryKey ? false : c.nullable})
      if (c.unsigned) throw new Error('SQL Server 不支持 UNSIGNED 字段')

      const value = defaultSql(c)
      statements.push(`${alter} ADD ${q(name)} ${typeSql(c)}${c.collation ? ` COLLATE ${q(c.collation)}` : ''}${c.autoIncrement ? ' IDENTITY(1,1)' : ''} ${c.nullable && !c.primaryKey ? 'NULL' : 'NOT NULL'}${value ? ` CONSTRAINT ${q(newDefaultName(table,name))} DEFAULT ${value}` : ''};`)
      comment(c,''); continue
    }
    if (original.autoIncrement !== c.autoIncrement) throw new Error(`SQL Server 不支持直接修改字段「${name}」的 IDENTITY 属性，请明确重建字段或表`)
    if (original.unsigned !== c.unsigned) throw new Error('SQL Server 不支持 UNSIGNED 字段')
    const typeChanged = original.baseType !== c.baseType || original.length !== c.length
    const physical = typeChanged || original.nullable !== (c.primaryKey ? false : c.nullable) || (original.collation || '') !== (c.collation || '')
    const defaultChanged = original.defaultType !== c.defaultType || original.defaultValue !== c.defaultValue
    const def = physical || defaultChanged ? definition(currentDdl,original.name.trim()) : undefined
    if (def?.identity) validateIdentity({...c,nullable:c.primaryKey ? false : c.nullable})
    if (def?.computed && (physical || defaultChanged)) throw new Error(`计算列「${name}」的表达式、类型、NULL 和默认值不能直接 ALTER，请明确重建计算列`)
    if (physical && def?.unknown) throw new Error(`无法安全保留字段「${name}」的不支持属性，请使用原始 DDL 明确修改`)
    if (physical && def?.filestream) throw new Error(`FILESTREAM 字段「${name}」不能直接修改类型或 NULL 属性，请使用原始 DDL 明确修改`)
    const replaceDefault = Boolean(def?.defaultSql) && (physical || defaultChanged)
    if (replaceDefault) {
      if (!def?.defaultName) throw new Error(`字段「${name}」的默认约束缺少名称，无法安全修改`)
      statements.push(`${alter} DROP CONSTRAINT ${q(def.defaultName)};`)
    }
    if (original.name.trim() !== name) statements.push(`EXEC ${q(schema)}.sys.sp_rename ${str(`${q(ssSchema)}.${q(table)}.${q(renameSources.get(c._id) || original.name.trim())}`)}, ${str(name)}, N'COLUMN';`)
    if (physical && def) {
      let collate = (original.collation || '') !== (c.collation || '') ? (c.collation ? q(c.collation) : 'database_default') : def.collation
      if (typeChanged && /^(?:bigint|int|smallint|tinyint|bit|decimal|numeric|float|real|money|smallmoney|date|datetime|datetime2|smalldatetime|datetimeoffset|time|uniqueidentifier|binary|varbinary|image|xml|sql_variant|timestamp|rowversion)$/i.test(c.baseType)) collate = ''
      statements.push(`${alter} ALTER COLUMN ${q(name)} ${typeChanged ? typeSql(c) : def.typeSql}${collate ? ` COLLATE ${collate}` : ''} ${c.nullable && !c.primaryKey ? 'NULL' : 'NOT NULL'}${def.sparse ? ' SPARSE' : ''};`)
    }
    if (defaultChanged || replaceDefault) {
      const value = defaultChanged ? defaultSql(c) : def?.defaultSql || ''
      if(value) statements.push(`${alter} ADD CONSTRAINT ${q(def?.defaultName || newDefaultName(table,name))} DEFAULT ${value} FOR ${q(name)};`)
    }
    comment(c,original.comment || '', original.commentExists ?? Boolean(original.comment))
  }
  if (rebuildPrimary) {
    const currentById = new Map(cols.map(c=>[c._id,c]))
    const keys: Array<{name:string;descending:boolean}> = []
    const kept = new Set<string>()
    for(const key of oldPrimary?.keys || []) {
      const original=originalByName.get(key.name)
      const current=original && currentById.get(original._id)
      if(current?.primaryKey) { keys.push({name:current.name.trim(),descending:key.descending}); kept.add(current._id) }
    }
    for(const c of cols) if(c.primaryKey && !kept.has(c._id)) keys.push({name:c.name.trim(),descending:false})
    const pk=oldPrimary || {name:newDefaultName(table,'PK').replace(/^DF_/,'PK_'),clustered:false,keys:[],options:'',placement:'',disabled:false}
    if(keys.length) statements.push(...renderPrimary(pk,keys,ref))
  }
  if (opts.comment !== undefined && opts.comment !== (opts.origComment ?? hydrateSqlServerTableComment(currentDdl))) {
    const existed = Boolean(opts.origComment) || descriptions(currentDdl).has(undefined)
    const action = !opts.comment ? 'drop' : existed ? 'update' : 'add'
    statements.push(`EXEC ${q(schema)}.sys.sp_${action}extendedproperty @name=N'MS_Description'${opts.comment ? `, @value=${str(opts.comment)}` : ''}, @level0type=N'SCHEMA', @level0name=${str(ssSchema)}, @level1type=N'TABLE', @level1name=${str(table)};`)
  }
  return statements
}

function descriptions(ddl: string): Map<string | undefined,string> {
  const comments = new Map<string | undefined,string>()
  const ts = tokens(ddl)
  const literal = (token: Token | undefined) => token?.text.startsWith("'") ? token.text.slice(1,-1).replace(/''/g,"'") : undefined
  const expressionText = (list: Token[]): string | undefined => {
    for (const token of list) {
      const value = literal(token)
      if (value !== undefined) return value
      if (token.text.startsWith('(')) {
        const nested = expressionText(tokens(token.text.slice(1,-1)))
        if (nested !== undefined) return nested
      }
    }
    return undefined
  }
  let propertyValue = ''
  for (let i = 0; i < ts.length; i++) {
    if (keyword(ts[i],'SET') && keyword(ts[i+1],'@DBTERM_PROPERTY_VALUE') && ts[i+2]?.text === '=') {
      let end = i + 3
      while(end < ts.length && ts[end].text !== ';') end++
      propertyValue = expressionText(ts.slice(i+3,end)) || ''
    }
    if (!keyword(ts[i],'SP_ADDEXTENDEDPROPERTY')) continue
    let end = i + 1
    while(end < ts.length && ts[end].text !== ';') end++
    const args = ts.slice(i+1,end)
    const argument = (name: string): string | undefined => {
      const at = args.findIndex(t => keyword(t,name))
      if (at < 0 || args[at+1]?.text !== '=') return undefined
      const value = args[at+2]
      if (keyword(value,'@DBTERM_PROPERTY_VALUE')) return propertyValue
      return literal(keyword(value,'N') ? args[at+3] : value)
    }
    if (argument('@NAME') === 'MS_Description') {
      const name = argument('@LEVEL2NAME')
      if(name !== undefined || argument('@LEVEL1TYPE') === 'TABLE') comments.set(name,argument('@VALUE') || '')
    }
  }
  return comments
}

/** Read the exact attributes omitted by table_columns; hydrate both current and original snapshots. */
export function hydrateSqlServerColumns<T extends SqlServerEditColumn>(ddl: string, cols: T[]): T[] {
  const comments = descriptions(ddl)
  const pkNames = new Set(primaryKey(ddl)?.keys.map(k=>k.name) || [])
  return cols.map(c => {
    const def = definition(ddl,c.name.trim())
    return {...c, collation: identifier(def.collation), autoIncrement:def.identity, primaryKey:pkNames.has(c.name.trim()),
      defaultType:def.defaultSql ? 'custom' : 'none', defaultValue:def.defaultSql,
      comment:comments.get(c.name.trim()) || '', commentExists:comments.has(c.name.trim()),
    }
  })
}

/** The builder separately tracks existence from DDL, so an existing empty property uses UPDATE. */
export function hydrateSqlServerTableComment(ddl: string): string { return descriptions(ddl).get(undefined) || '' }

/** Catalog primary keys appear in table_indexes under their constraint name, not necessarily PRIMARY. */
export function sqlServerPrimaryKeyName(ddl: string): string | undefined {
  return ddl.trim() ? primaryKey(ddl)?.name : undefined
}
