import { parseIndexKeyParts } from './indexKeyParts.ts'
import { preservedNativeIndexSql } from './nativeDdlIndexEdit.ts'
import { mysqlDdlIndexDefinition } from './mysqlDdlIndexOrder.ts'
import type { ConnType } from '../../types'
import { dialectFamily, qid, tableRef } from '../../utils/sqlDialect.ts'

export interface IndexSpec { _id?: string; keyParts?: string[]; name: string; columns: string; unique: boolean; method: 'BTREE' | 'HASH' | 'FULLTEXT' | 'SPATIAL' | 'DEFAULT' }

/** Display order only: moving an index must not produce a database rebuild. */
export function moveIndex<T extends { _id: string }>(indexes: T[], id: string, direction: -1 | 1): T[] {
  const from = indexes.findIndex(index => index._id === id)
  const to = from + direction
  if (from < 0 || to < 0 || to >= indexes.length) return indexes
  const next = [...indexes]
  ;[next[from], next[to]] = [next[to], next[from]]
  return next
}

export interface MysqlTableOptionState {
  loaded: boolean
  engine: string
  charset: string
  collation: string
  originalEngine: string
  originalCharset: string
  originalCollation: string
}

/**
 * Build MySQL table options only from a successfully loaded original snapshot.
 * An empty snapshot means metadata loading failed, not that the table has no
 * engine/charset. Emitting the UI defaults in that state changes unrelated
 * table metadata when the user only adds a column.
 */
export function buildMysqlTableOptionClauses(state: MysqlTableOptionState): string[] {
  if (!state.loaded) return []
  const out: string[] = []
  if (state.engine && state.engine !== state.originalEngine) out.push(`  ENGINE=${state.engine}`)
  // A successful metadata query does not guarantee TABLE_COLLATION was present.
  // In that case the form still shows its utf8mb4 default; writing it back would
  // silently alter the table when the user only adds a column.
  if (state.charset && state.originalCharset && state.charset !== state.originalCharset) {
    out.push(`  DEFAULT CHARSET=${state.charset}`)
  }
  if (state.collation && state.originalCollation && state.collation !== state.originalCollation) {
    out.push(`  COLLATE=${state.collation}`)
  }
  return out
}

/** In edit mode, wait for the actual table charset before requesting its collations. */
export function shouldFetchMysqlCollations(isMysql: boolean, isEdit: boolean, tableOptionsLoaded: boolean, charset: string): boolean {
  return isMysql && !!charset && (!isEdit || tableOptionsLoaded)
}

function sameColumns(a: string, b: string, ignoreCase = false): boolean {
  const norm = (s: string) => {
    const value = s.split(',').map(x => x.trim()).filter(Boolean).join('\u0001')
    return ignoreCase ? value.toLowerCase() : value
  }
  return norm(a) === norm(b)
}

/** Existing indexes may carry prefix lengths, expressions and options absent from the summary. */
export function validateMysqlExistingIndexEdits(indexes: IndexSpec[], originals: IndexSpec[], originalDdl = ''): string | null {
  const currentById = new Map(indexes.filter(i => i._id).map(i => [i._id!, i]))
  const currentByName = new Map(indexes.map(i => [i.name.toLowerCase(), i]))
  for (const original of originals) {
    if (original.columns.trim()) continue
    const current = (original._id ? currentById.get(original._id) : undefined)
      ?? currentByName.get(original.name.toLowerCase())
    if (current && mysqlDdlIndexDefinition(originalDdl, original.name) && (current.columns === original.columns || current.keyParts)) continue
    if (current && (current.name !== original.name || current.columns !== original.columns
      || current.unique !== original.unique || current.method !== original.method)) {
      return '复杂索引定义不能从摘要安全修改；可删除，修改请在 SQL 编辑器中操作'
    }
  }
  return null
}

export function buildIndexAlterStatements(ct: ConnType, schema: string, table: string, indexes: IndexSpec[], origIndexes: IndexSpec[], ssSchema?: string, originalDdl = ''): string[] {
  if (dialectFamily(ct) === 'mysql') {
    const error = validateMysqlExistingIndexEdits(indexes, origIndexes, originalDdl)
    if (error) throw new Error(error)
  }
  const out: string[] = []
  const oldIndexes = origIndexes.filter(i => i.name.trim())
  indexes = indexes.map(i => !i.name.trim() && (i.columns.trim() || i.keyParts?.length) ? { ...i, name: i.columns.trim() ? 'idx_' + i.columns.split(',').map(s => s.trim()).filter(Boolean).join('_') : 'idx_expression' } : i)
  const fam = dialectFamily(ct)
  const dropIndex = (name: string) => fam === 'mysql' ? `  DROP INDEX ${qid(ct, name.trim())}`
    : fam === 'mssql' ? `DROP INDEX ${qid(ct, name.trim())} ON ${tableRef(ct, schema, table, ssSchema)};`
    : fam === 'postgres' ? `DROP INDEX ${qid(ct, schema)}.${qid(ct, name.trim())};`
    : `DROP INDEX ${qid(ct, name.trim())};`
  const changed = (a: IndexSpec, b: IndexSpec) => JSON.stringify(a.keyParts) !== JSON.stringify(b.keyParts) || a.unique !== b.unique || !sameColumns(a.columns, b.columns, fam === 'mysql') || a.method !== b.method
  const matched = new Map<IndexSpec, IndexSpec>()
  for (const oldIdx of oldIndexes) {
    const next = (oldIdx._id && indexes.find(i => i._id === oldIdx._id))
      ?? indexes.find(i => fam === 'postgres'
        ? i.name.trim() === oldIdx.name.trim()
        : i.name.trim().toLowerCase() === oldIdx.name.trim().toLowerCase())
    if (next) matched.set(oldIdx, next)
  }
  for (const oldIdx of oldIndexes) {
    const next = matched.get(oldIdx)
    if (!next) {
      out.push(dropIndex(oldIdx.name))
      continue
    }
    // FUNCTIONAL INDEX 的 COLUMN_NAME 为 NULL；保留时不重建，明确删除时仍可按名称删除。
    if (!oldIdx.columns.trim() && next.name === oldIdx.name && next.columns === oldIdx.columns
      && next.unique === oldIdx.unique && next.method === oldIdx.method && JSON.stringify(next.keyParts) === JSON.stringify(oldIdx.keyParts)) continue
    if (next.name !== oldIdx.name || changed(next, oldIdx)) out.push(dropIndex(oldIdx.name))
  }
  for (const idx of indexes.filter(i => i.name.trim())) {
    const oldIdx = [...matched.entries()].find(([, current]) => current === idx)?.[0]
    if (!idx.columns.trim() && !idx.keyParts && !oldIdx) continue
    if (oldIdx && !changed(idx, oldIdx) && idx.name === oldIdx.name) continue
    if (!idx.columns.trim() && !idx.keyParts && oldIdx?.columns.trim()) throw new Error('索引至少需要一个字段')
    if (!oldIdx || idx.name !== oldIdx.name || changed(idx, oldIdx)) {
      const colsSql = idx.columns.split(',').map(s => s.trim()).filter(Boolean).map(s => qid(ct, s)).join(', ')
      if (fam === 'mysql') {
        const using = idx.method === 'HASH' ? ' USING HASH'
          : idx.method === 'BTREE' && oldIdx && oldIdx.method !== 'BTREE' ? ' USING BTREE' : ''
        const definition = oldIdx ? mysqlDdlIndexDefinition(originalDdl, oldIdx.name) : null
        if (oldIdx && definition === null) throw new Error(`无法从原始 DDL 读取索引 ${oldIdx.name}，已停止生成 ALTER`)
        const suffix = definition?.suffix ?? ''
        const keys = idx.keyParts ? parseIndexKeyParts(idx.keyParts.join(', '), ct).join(', ')
          : definition && oldIdx && sameColumns(idx.columns, oldIdx.columns, true)
          ? definition.parts.map(part => part.sql).join(', ')
          : idx.columns.split(',').map(s => s.trim()).filter(Boolean).map(column =>
            definition?.parts.find(part => part.column?.toLowerCase() === column.toLowerCase())?.sql ?? qid(ct, column)).join(', ')
        out.push(`  ADD ${idx.method === 'FULLTEXT' ? 'FULLTEXT INDEX' : idx.method === 'SPATIAL' ? 'SPATIAL INDEX' : idx.unique ? 'UNIQUE INDEX' : 'INDEX'} ${qid(ct, idx.name.trim())} (${keys})${using}${suffix ? ' ' + suffix : ''}`)
      } else if (oldIdx && (fam === 'postgres' || fam === 'mssql')) {
        out.push(...preservedNativeIndexSql(ct, schema, table, idx, oldIdx, originalDdl, ssSchema))
      } else {
        out.push(`CREATE ${idx.unique ? 'UNIQUE ' : ''}INDEX ${qid(ct, idx.name.trim())} ON ${tableRef(ct, schema, table, ssSchema)}${fam === 'postgres' && idx.method === 'HASH' ? ' USING hash' : ''} (${idx.keyParts ? parseIndexKeyParts(idx.keyParts.join(', '), ct).join(', ') : colsSql});`)
      }
    }
  }
  return out
}
