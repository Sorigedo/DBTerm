import { qid, sqlStr, tableRef } from '../../utils/sqlDialect.ts'

export interface TriggerSpec {
  _id: string
  name: string
  timing: 'BEFORE' | 'AFTER'
  event: 'INSERT' | 'UPDATE' | 'DELETE'
  body: string
  definer?: string
  sqlMode?: string
  characterSetClient?: string
  collationConnection?: string
  actionOrder?: number
}
export interface StructureStatement {
  sql: string
  mysqlContext?: { sqlMode: string; characterSetClient: string; collationConnection: string }
}

export function mysqlTriggerMetadataQuery(schema: string, table: string): string {
  return 'SELECT CAST(TRIGGER_NAME AS CHAR), CAST(ACTION_TIMING AS CHAR), CAST(EVENT_MANIPULATION AS CHAR), CAST(ACTION_STATEMENT AS CHAR), CAST(DEFINER AS CHAR), CAST(SQL_MODE AS CHAR), CAST(CHARACTER_SET_CLIENT AS CHAR), CAST(COLLATION_CONNECTION AS CHAR), CAST(ACTION_ORDER AS CHAR) FROM information_schema.TRIGGERS WHERE EVENT_OBJECT_SCHEMA=' + sqlStr(schema) + ' AND EVENT_OBJECT_TABLE=' + sqlStr(table) + ' ORDER BY ACTION_TIMING, EVENT_MANIPULATION, ACTION_ORDER'
}

export function parseMysqlTriggerRows(rows: (string | null)[][]): TriggerSpec[] {
  return rows.map(r => {
    if (!r[0] || !r[3]?.trim() || r[4] == null || r[5] == null || !r[6] || !r[7]) throw new Error(`触发器 ${r[0] ?? ''} 的完整定义不可读，请检查查看权限后重试`)
    if (!['BEFORE','AFTER'].includes(r[1] ?? '') || !['INSERT','UPDATE','DELETE'].includes(r[2] ?? '')) throw new Error('触发器事件类型无法识别')
    return { _id: r[0], name: r[0], timing: r[1] as TriggerSpec['timing'], event: r[2] as TriggerSpec['event'], body: r[3], definer: r[4], sqlMode: r[5], characterSetClient: r[6], collationConnection: r[7], actionOrder: Number(r[8] ?? 0) }
  })
}

export function buildMysqlTriggerEdits(schema: string, table: string, current: TriggerSpec[], original: TriggerSpec[]): StructureStatement[] {
  const currentById = new Map(current.map(tr => [tr._id, tr]))
  const originalById = new Map(original.map(tr => [tr._id, tr]))
  const changed = (a: TriggerSpec, b: TriggerSpec) => a.name !== b.name || a.body !== b.body || a.timing !== b.timing || a.event !== b.event
  const names = new Set<string>()
  for (const tr of current) {
    if (!tr.name.trim()) throw new Error('触发器名称不能为空')
    if (!tr.body.trim()) throw new Error(`触发器 ${tr.name} 的内容不能为空`)
    if (!['BEFORE','AFTER'].includes(tr.timing) || !['INSERT','UPDATE','DELETE'].includes(tr.event)) throw new Error('触发器事件类型无效')
    if (names.has(tr.name.trim().toLowerCase())) throw new Error('触发器不能重名')
    names.add(tr.name.trim().toLowerCase())
  }
  const out: StructureStatement[] = []
  const available = new Set(original.filter(tr => {
    const next = currentById.get(tr._id)
    return next && !changed(tr, next)
  }).map(tr => tr._id))
  for (const tr of original) {
    const next = currentById.get(tr._id)
    if (!next || changed(tr, next)) out.push({ sql: `DROP TRIGGER ${tableRef('mysql', schema, tr.name)};` })
  }
  // Preserve the original execution order even if users rearrange cards.
  const ordered = [...current].sort((a,b) => (originalById.get(a._id)?.actionOrder ?? Number.MAX_SAFE_INTEGER) - (originalById.get(b._id)?.actionOrder ?? Number.MAX_SAFE_INTEGER))
  for (const tr of ordered) {
    const old = originalById.get(tr._id)
    if (old && !changed(old, tr)) continue
    let definer = ''
    if (old?.definer) {
      const split = old.definer.lastIndexOf('@')
      if (split <= 0) throw new Error(`触发器 ${old.name} 的定义者格式无效`)
      definer = ` DEFINER=${qid('mysql', old.definer.slice(0, split))}@${qid('mysql', old.definer.slice(split + 1))}`
    }
    let order = ''
    if (old && tr.timing === old.timing && tr.event === old.event) {
      const siblings = ordered.filter(t => t.timing === tr.timing && t.event === tr.event && available.has(t._id))
      const following = siblings.find(t => (originalById.get(t._id)?.actionOrder ?? Infinity) > (old.actionOrder ?? 0))
      const preceding = siblings.filter(t => (originalById.get(t._id)?.actionOrder ?? Infinity) < (old.actionOrder ?? 0))
      const previous = preceding[preceding.length - 1]
      if (following) order = ` PRECEDES ${qid('mysql', following.name)}`
      else if (previous) order = ` FOLLOWS ${qid('mysql', previous.name)}`
    }
    const body = tr.body.trim().replace(/;\s*$/, '')
    const statement: StructureStatement = { sql: `CREATE${definer} TRIGGER ${tableRef('mysql', schema, tr.name.trim())} ${tr.timing} ${tr.event}\nON ${tableRef('mysql', schema, table)} FOR EACH ROW${order}\n${body};` }
    if (old) {
      if (old.sqlMode == null || !old.characterSetClient || !old.collationConnection) throw new Error(`触发器 ${old.name} 的创建上下文不完整，请重新加载`)
      statement.mysqlContext = {sqlMode:old.sqlMode,characterSetClient:old.characterSetClient,collationConnection:old.collationConnection}
    }
    out.push(statement)
    available.add(tr._id)
  }
  return out
}
