import { qid, sqlStr, tableRef } from '../../utils/sqlDialect.ts'

export interface PgEditColumn {
  _id: string; name: string; baseType: string; length: string; unsigned: boolean
  nullable: boolean; primaryKey: boolean; autoIncrement: boolean
  defaultType: 'none' | 'null' | 'empty' | 'timestamp' | 'timestamp_update' | 'zero' | 'custom'
  defaultValue: string; comment: string
  pgIdentity?: string; pgGenerated?: string; pgPrimaryConstraint?: string
  pgPrimaryDeferrable?: boolean; pgPrimaryDeferred?: boolean
}
interface MetadataColumn {
  name: string; comment: string; identity: string; defaultSql: string | null; generated: string
  primaryKey: boolean; primaryConstraint?: string; primaryDeferrable: boolean; primaryDeferred: boolean
}
export interface PgColumnMetadata { columns: MetadataColumn[]; tableComment: string }
interface Rows { columns: string[]; rows: (string | number | boolean | null)[][] }
const q = (value: string) => qid('postgres',value)
const serialDefault = (value: string) => /^\s*nextval\s*\(/i.test(value)
/** One server-side transaction owns the lock, name allocation, backfill and default. */
function sequenceSetup(schema:string,table:string,c:PgEditColumn,addColumn=false,physicalSql:string[]=[]):string {
  const column=c.name.trim(),ref=tableRef('postgres',schema,table),qColumn=q(column)
  // ASCII names remain below PostgreSQL's 63-byte identifier limit, including suffixes.
  let hash=2166136261
  for(const char of `${schema}\0${table}\0${column}`)hash=Math.imul(hash ^ char.charCodeAt(0),16777619)
  const base=`dbterm_seq_${(hash >>> 0).toString(16)}`
  const body=`DECLARE seq_name text; candidate integer := 0; next_value bigint; BEGIN
    LOCK TABLE ${ref} IN ACCESS EXCLUSIVE MODE;
    ${physicalSql.join('\n    ')}
    ${addColumn ? `ALTER TABLE ${ref} ADD COLUMN ${qColumn} ${typeSql(c)};` : ''}
    SELECT GREATEST(COALESCE(MAX(${qColumn})::numeric,0)+1,1)::bigint INTO next_value FROM ${ref};
    LOOP
      seq_name := ${sqlStr(base)} || '_' || candidate::text;
      candidate := candidate + 1;
      IF NOT EXISTS (SELECT 1 FROM pg_class r JOIN pg_namespace n ON n.oid=r.relnamespace WHERE n.nspname=${sqlStr(schema)} AND r.relname=seq_name) THEN
        BEGIN
          EXECUTE format('CREATE SEQUENCE %I.%I',${sqlStr(schema)},seq_name);
          EXIT;
        EXCEPTION WHEN duplicate_table THEN NULL;
        END;
      END IF;
    END LOOP;
    PERFORM setval(format('%I.%I',${sqlStr(schema)},seq_name)::regclass,next_value,false);
    EXECUTE format('ALTER TABLE %I.%I ALTER COLUMN %I SET DEFAULT nextval(%L::regclass)',${sqlStr(schema)},${sqlStr(table)},${sqlStr(column)},format('%I.%I',${sqlStr(schema)},seq_name));
    EXECUTE format('ALTER SEQUENCE %I.%I OWNED BY %I.%I.%I',${sqlStr(schema)},seq_name,${sqlStr(schema)},${sqlStr(table)},${sqlStr(column)});
    ${addColumn ? `EXECUTE format('UPDATE %I.%I SET %I=nextval(%L::regclass) WHERE %I IS NULL',${sqlStr(schema)},${sqlStr(table)},${sqlStr(column)},format('%I.%I',${sqlStr(schema)},seq_name),${sqlStr(column)});` : ''}
    ${!c.nullable || c.primaryKey ? `ALTER TABLE ${ref} ALTER COLUMN ${qColumn} SET NOT NULL;` : ''}
  END;`
  let tag='$dbterm_seq$';while(body.includes(tag))tag=tag.replace(/\$$/,'_$')
  return `DO ${tag}${body}${tag};`
}

/** JSON access keeps old compatible catalogs without attidentity/attgenerated readable. */
export function buildPgColumnMetadataQuery(schema: string, table: string): string {
  return `SELECT a.attname AS name, COALESCE(col_description(t.oid,a.attnum),'') AS comment,
    COALESCE(to_jsonb(a)->>'attidentity','') AS identity, pg_get_expr(d.adbin,d.adrelid) AS default_sql,
    COALESCE(to_jsonb(a)->>'attgenerated','') AS generated,
    EXISTS(SELECT 1 FROM pg_constraint p WHERE p.conrelid=t.oid AND p.contype='p' AND a.attnum=ANY(p.conkey)) AS primary_key,
    (SELECT p.conname FROM pg_constraint p WHERE p.conrelid=t.oid AND p.contype='p') AS primary_constraint,
    (SELECT p.condeferrable FROM pg_constraint p WHERE p.conrelid=t.oid AND p.contype='p') AS primary_deferrable,
    (SELECT p.condeferred FROM pg_constraint p WHERE p.conrelid=t.oid AND p.contype='p') AS primary_deferred,
    COALESCE(obj_description(t.oid,'pg_class'),'') AS table_comment
    FROM pg_attribute a JOIN pg_class t ON t.oid=a.attrelid JOIN pg_namespace n ON n.oid=t.relnamespace
    LEFT JOIN pg_attrdef d ON d.adrelid=t.oid AND d.adnum=a.attnum
    WHERE n.nspname=${sqlStr(schema)} AND t.relname=${sqlStr(table)} AND a.attnum>0 AND NOT a.attisdropped ORDER BY a.attnum`
}

export function parsePgColumnMetadata(result: Rows): PgColumnMetadata {
  const required=['name','comment','identity','default_sql','generated','primary_key','table_comment']
  const names=result.columns.map(c=>c.toLowerCase())
  if (required.some(name=>!names.includes(name)) || !result.rows.length) throw new Error('PostgreSQL 字段元数据不完整，请重新加载')
  let tableComment=''
  const columns=result.rows.map(row=>{
    const data=Object.fromEntries(names.map((name,i)=>[name,row[i]]))
    const text=(key:string)=>String(data[key] ?? '')
    const bool=(key:string)=>[true,1,'1','t','true'].includes(data[key] as string)
    if (!text('name') || !['','a','d'].includes(text('identity'))) throw new Error('PostgreSQL 字段元数据无效')
    tableComment=text('table_comment')
    return {name:text('name'),comment:text('comment'),identity:text('identity'),defaultSql:data.default_sql == null ? null : text('default_sql'),generated:text('generated'),primaryKey:bool('primary_key'),primaryConstraint:text('primary_constraint') || undefined,primaryDeferrable:bool('primary_deferrable'),primaryDeferred:bool('primary_deferred')}
  })
  return {columns,tableComment}
}

export function hydratePgColumns<T extends PgEditColumn>(cols: T[], metadata: PgColumnMetadata): T[] {
  const byName=new Map(metadata.columns.map(c=>[c.name,c]))
  return cols.map(c=>{
    const meta=byName.get(c.name)
    if(!meta) throw new Error(`字段「${c.name}」的 PostgreSQL 元数据缺失，请重新加载`)
    const value=meta.generated ? null : meta.defaultSql
    return {...c,comment:meta.comment,primaryKey:meta.primaryKey,autoIncrement:Boolean(meta.identity) || Boolean(value && serialDefault(value)),defaultType:value === null ? 'none' : 'custom',defaultValue:value || '',pgIdentity:meta.identity,pgGenerated:meta.generated,pgPrimaryConstraint:meta.primaryConstraint,pgPrimaryDeferrable:meta.primaryDeferrable,pgPrimaryDeferred:meta.primaryDeferred}
  })
}

function typeSql(c: PgEditColumn): string {
  const ident='(?:[A-Za-z_][\\w$]*|"(?:[^"]|"")+")'
  if (!new RegExp(`^${ident}(?:\\.${ident})?(?:\\s+(?:varying|precision|with|without|time|zone))*(?:\\[\\])*$`,'i').test(c.baseType.trim())) throw new Error(`字段「${c.name}」的类型无效`)
  if(c.length.trim() && !/^\d+(?:\s*,\s*\d+)?$/.test(c.length.trim())) throw new Error(`字段「${c.name}」的长度或精度无效`)
  // Precision precedes time-zone qualification and array suffixes.
  return c.length.trim() ? c.baseType.trim().replace(/(?=\s+(?:with|without)\b|(?:\[\])+$|$)/i,`(${c.length.trim()})`) : c.baseType.trim()
}

/** User text is a literal unless it explicitly uses expression syntax. Never split it. */
function defaultSql(c: PgEditColumn): string | null {
  switch(c.defaultType) {
    case 'none': return null
    case 'null': return 'NULL'
    case 'empty': return "''"
    case 'zero': return '0'
    case 'timestamp': return 'CURRENT_TIMESTAMP'
    case 'timestamp_update': throw new Error('PostgreSQL 不支持 ON UPDATE 默认值，请使用触发器')
    case 'custom': {
      const value=c.defaultValue.trim()
      if(!value) throw new Error(`字段「${c.name}」的自定义默认值不能为空`)
      if(!/^(?:[+-]?\d+(?:\.\d+)?|true|false|null|current_timestamp(?:\(\d+\))?|current_date|current_time|current_user|session_user|user|localtime|localtimestamp)$/i.test(value)
        && !/^(?:\(|(?:[\w".]+)\s*\(|(?:[eEnN])?'|\$[\w]*\$|ARRAY\s*\[|CASE\s)/i.test(value)) return sqlStr(c.defaultValue)
      let quote='',depth=0
      for(let i=0;i<value.length;i++) {
        const ch=value[i]
        if(quote) {
          if(quote.startsWith('$')) {if(value.startsWith(quote,i)){i+=quote.length-1;quote=''}}
          else if(ch===quote) {if(value[i+1]===quote)i++;else quote=''}
          else if(ch==='\\' && quote==="'" && /^[eE]'/.test(value)) i++
        } else if(ch==="'" || ch==='"') quote=ch
        else if(ch==='$') {const dollar=value.slice(i).match(/^\$\w*\$/)?.[0];if(dollar){quote=dollar;i+=dollar.length-1}}
        else if(ch==='(')depth++
        else if(ch===')'){if(--depth<0)throw new Error('默认值表达式括号不完整')}
        else if(ch===';' || value.startsWith('--',i) || value.startsWith('/*',i)) throw new Error('默认值必须是单个表达式，不能包含多条语句或注释')
      }
      if(quote || depth)throw new Error('默认值表达式引号或括号不完整')
      return value
    }
  }
}

export function buildPgColumnAlter(opts: {
  connType: string; schema: string; table: string; cols: PgEditColumn[]; origCols: PgEditColumn[]
  currentDdl: string; comment: string; origComment: string
}): string[] {
  const {connType,schema,table,cols,origCols,comment,origComment}=opts
  if(!['postgres','kingBase','openGauss'].includes(connType))throw new Error('该字段编辑器仅支持 PostgreSQL 兼容数据库')
  if(!cols.length)throw new Error('至少保留一个字段')
  if(cols.some(c=>!c.name.trim()))throw new Error('字段名不能为空')
  if(new Set(cols.map(c=>c.name.trim())).size!==cols.length)throw new Error('字段名不能重复')
  const ref=tableRef('postgres',schema,table),alter=`ALTER TABLE ${ref}`,out:string[]=[]
  const original=new Map(origCols.map(c=>[c._id,c])),ids=new Set(cols.map(c=>c._id))
  const oldPk=origCols.filter(c=>c.primaryKey),newPk=cols.filter(c=>c.primaryKey)
  const pkChanged=oldPk.length!==newPk.length || oldPk.some(c=>!newPk.some(n=>n._id===c._id))
  const oldPkMetadata=oldPk[0]
  if(pkChanged && oldPk.length) {
    if(oldPkMetadata.pgPrimaryConstraint)out.push(`${alter} DROP CONSTRAINT ${q(oldPkMetadata.pgPrimaryConstraint)};`)
    else {
      const body=`DECLARE constraint_name text; BEGIN SELECT p.conname INTO constraint_name FROM pg_constraint p JOIN pg_class t ON t.oid=p.conrelid JOIN pg_namespace n ON n.oid=t.relnamespace WHERE p.contype='p' AND n.nspname=${sqlStr(schema)} AND t.relname=${sqlStr(table)}; IF constraint_name IS NOT NULL THEN EXECUTE format('ALTER TABLE %I.%I DROP CONSTRAINT %I',${sqlStr(schema)},${sqlStr(table)},constraint_name); END IF; END;`
      let tag='$dbterm_pk$';while(body.includes(tag))tag=tag.replace(/\$$/,'_$')
      out.push(`DO ${tag}${body}${tag};`)
    }
  }
  for(const c of origCols)if(!ids.has(c._id))out.push(`${alter} DROP COLUMN ${q(c.name.trim())};`)
  const renames=cols.filter(c=>original.has(c._id) && original.get(c._id)!.name.trim()!==c.name.trim())
  const sources=new Map<string,string>(),occupied=new Set([...cols,...origCols].map(c=>c.name.trim()))
  if(renames.some(c=>origCols.some(o=>o._id!==c._id && ids.has(o._id) && o.name.trim()===c.name.trim()))) {
    let i=0
    for(const c of renames){let temp:string;do{temp=`__dbterm_pg_${i++}`}while(occupied.has(temp));occupied.add(temp);out.push(`${alter} RENAME COLUMN ${q(original.get(c._id)!.name.trim())} TO ${q(temp)};`);sources.set(c._id,temp)}
  }
  for(const c of renames)out.push(`${alter} RENAME COLUMN ${q(sources.get(c._id) || original.get(c._id)!.name.trim())} TO ${q(c.name.trim())};`)
  for(const c of cols) {
    const before=original.get(c._id),name=q(c.name.trim()),column=`${alter} ALTER COLUMN ${name}`
    if(c.unsigned && (!before || !before.unsigned))throw new Error('PostgreSQL 不支持 UNSIGNED 字段')
    const identityChanged=(!before && c.autoIncrement) || (before && before.autoIncrement!==c.autoIncrement)
    if(!before) {
      if(c.autoIncrement && c.defaultType!=='none' && c.defaultType!=='null')throw new Error(`自增字段「${c.name}」不能同时设置默认值`)
      const value=c.autoIncrement ? null : defaultSql(c)
      if(c.autoIncrement && connType!=='postgres') {
        out.push(sequenceSetup(schema,table,c,true))
        if(c.comment)out.push(`COMMENT ON COLUMN ${ref}.${name} IS ${sqlStr(c.comment)};`)
        continue
      }
      out.push(`${alter} ADD COLUMN ${name} ${typeSql(c)}${c.autoIncrement ? ' GENERATED BY DEFAULT AS IDENTITY' : ''}${value!==null ? ` DEFAULT ${value}` : ''} ${c.primaryKey || c.autoIncrement || !c.nullable ? 'NOT NULL' : 'NULL'};`)
      if(c.comment)out.push(`COMMENT ON COLUMN ${ref}.${name} IS ${sqlStr(c.comment)};`)
      continue
    }
    const typeChanged=before.baseType!==c.baseType || before.length!==c.length
    const defaultChanged=before.defaultType!==c.defaultType || before.defaultValue!==c.defaultValue
    if(identityChanged && !c.autoIncrement && defaultChanged && c.defaultType==='custom' && serialDefault(c.defaultValue))throw new Error(`关闭字段「${c.name}」的自增时不能同时设置 nextval 默认值`)
    if(before.pgGenerated && (typeChanged || defaultChanged || identityChanged))throw new Error(`生成列「${c.name}」不能通过普通类型、默认值或自增编辑重建表达式`)
    if(before.pgIdentity && defaultChanged && !(identityChanged && !c.autoIncrement))throw new Error(`IDENTITY 字段「${c.name}」不支持普通默认值，请先关闭自增`)
    if(identityChanged && !c.autoIncrement)out.push(`${column} ${before.pgIdentity ? 'DROP IDENTITY' : 'DROP DEFAULT'};`)
    const oldDefault=before.defaultType!=='none' && !before.pgGenerated && !before.pgIdentity
    const removingAuto=Boolean(identityChanged && !c.autoIncrement)
    const addingAuto=Boolean(identityChanged && c.autoIncrement)
    if(addingAuto && connType!=='postgres') {
      if(before.pgGenerated)throw new Error(`生成列「${c.name}」不能设置自增`)
      if(c.nullable)throw new Error(`自增字段「${c.name}」必须设为不可空`)
      if(defaultChanged && c.defaultType!=='none' && c.defaultType!=='null')throw new Error(`自增字段「${c.name}」不能同时设置普通默认值`)
      const physical:string[]=[]
      if(oldDefault)physical.push(`${column} DROP DEFAULT;`)
      if(typeChanged)physical.push(`${column} TYPE ${typeSql(c)};`)
      out.push(sequenceSetup(schema,table,c,false,physical))
      if(before.comment!==c.comment)out.push(`COMMENT ON COLUMN ${ref}.${name} IS ${c.comment ? sqlStr(c.comment) : 'NULL'};`)
      continue
    }
    const dropForType=Boolean(typeChanged && oldDefault && !removingAuto)
    if(dropForType || (addingAuto && oldDefault))out.push(`${column} DROP DEFAULT;`)
    if(typeChanged)out.push(`${column} TYPE ${typeSql(c)};`)
    if(before.nullable!==c.nullable)out.push(`${column} ${c.nullable && !c.primaryKey ? 'DROP NOT NULL' : 'SET NOT NULL'};`)
    if(addingAuto) {
      if(c.nullable)throw new Error(`IDENTITY 字段「${c.name}」必须设为不可空`)
      out.push(`${column} ADD GENERATED BY DEFAULT AS IDENTITY;`)
    } else if(defaultChanged || dropForType) {
      // pg_get_expr output is authoritative when only the type changed.
      const value=!defaultChanged && before.defaultType==='custom' ? before.defaultValue : defaultSql(c)
      if(c.autoIncrement && !before.pgIdentity && (value===null || !serialDefault(value)))throw new Error(`serial 字段「${c.name}」的自增依赖 nextval 默认值，请先关闭自增再修改默认值`)
      if(!removingAuto || defaultChanged)out.push(`${column} ${value===null ? 'DROP DEFAULT' : `SET DEFAULT ${value}`};`)
    }
    if(before.comment!==c.comment)out.push(`COMMENT ON COLUMN ${ref}.${name} IS ${c.comment ? sqlStr(c.comment) : 'NULL'};`)
  }
  if(pkChanged && newPk.length)out.push(`${alter} ADD${oldPkMetadata?.pgPrimaryConstraint ? ` CONSTRAINT ${q(oldPkMetadata.pgPrimaryConstraint)}` : ''} PRIMARY KEY (${newPk.map(c=>q(c.name.trim())).join(', ')})${oldPkMetadata?.pgPrimaryDeferrable ? ` DEFERRABLE INITIALLY ${oldPkMetadata.pgPrimaryDeferred ? 'DEFERRED' : 'IMMEDIATE'}` : ''};`)
  if(comment!==origComment)out.push(`COMMENT ON TABLE ${ref} IS ${comment ? sqlStr(comment) : 'NULL'};`)
  return out
}
