import type { ConnType } from '../../types'
import { DB_TOOL_IDS, isDbToolVisible, type DbToolId } from './dbToolsCatalogStrategy.ts'

const DB_TOOL_ID_SET = new Set<string>(DB_TOOL_IDS)

/** Catalog tools use the menu support matrix; non-catalog routes keep their own dispatch behavior. */
export function isDbToolRouteEligible(tool: string, connType: ConnType): boolean {
  if (!DB_TOOL_ID_SET.has(tool)) return true
  return isDbToolVisible(connType, tool as DbToolId)
}
