import type { DbObjRef } from '../stores/dbClipboardStore.ts'

export interface MigratePreset {
  srcId: string
  srcSchema: string
  srcTable: string
  dstId: string
  dstSchema: string
  srcTables?: string[]
}

export function makeTableMigratePreset(
  source: Pick<DbObjRef, 'connectionId' | 'schema'>,
  target: Pick<DbObjRef, 'connectionId' | 'schema'>,
  tableNames: string[],
): MigratePreset {
  return {
    srcId: source.connectionId,
    srcSchema: source.schema,
    srcTable: tableNames[0],
    srcTables: tableNames.length > 1 ? tableNames : undefined,
    dstId: target.connectionId,
    dstSchema: target.schema,
  }
}
