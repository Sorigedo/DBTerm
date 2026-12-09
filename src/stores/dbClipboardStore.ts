import { create } from 'zustand'
import type { ConnType } from '../types'

export type DbObjType = 'table' | 'view' | 'function' | 'procedure'

const DB_CLIPBOARD_STORAGE_KEY = 'dbterm-db-object-clipboard'

/** 库树中一个可被选中/复制的对象（表/视图/函数/存储过程） */
export interface DbObjRef {
  connectionId: string
  connType: ConnType
  schema: string
  objType: DbObjType
  name: string
}

export interface SerializedDbClipboard {
  clipboard: DbObjRef
  clipboardTables: string[]
}

function isDbObjRef(value: unknown): value is DbObjRef {
  if (!value || typeof value !== 'object') return false
  const o = value as Partial<DbObjRef>
  return typeof o.connectionId === 'string'
    && typeof o.connType === 'string'
    && typeof o.schema === 'string'
    && (o.objType === 'table' || o.objType === 'view' || o.objType === 'function' || o.objType === 'procedure')
    && typeof o.name === 'string'
}

export function serializeDbClipboard(clipboard: DbObjRef, clipboardTables: string[]): string {
  return JSON.stringify({ clipboard, clipboardTables })
}

export function deserializeDbClipboard(raw: string | null | undefined): SerializedDbClipboard | null {
  if (!raw) return null
  try {
    const parsed = JSON.parse(raw) as Partial<SerializedDbClipboard>
    if (!isDbObjRef(parsed.clipboard) || !Array.isArray(parsed.clipboardTables)
      || parsed.clipboardTables.some(name => typeof name !== 'string')) return null
    const names = parsed.clipboardTables.filter(Boolean)
    return { clipboard: parsed.clipboard, clipboardTables: names.length ? names : [parsed.clipboard.name] }
  } catch {
    return null
  }
}

function readPersistedClipboard(): SerializedDbClipboard | null {
  try { return deserializeDbClipboard(globalThis.localStorage?.getItem(DB_CLIPBOARD_STORAGE_KEY)) } catch { return null }
}

function persistClipboard(clipboard: DbObjRef | null, clipboardTables: string[] = []): void {
  try {
    if (clipboard) globalThis.localStorage?.setItem(DB_CLIPBOARD_STORAGE_KEY, serializeDbClipboard(clipboard, clipboardTables))
    else globalThis.localStorage?.removeItem(DB_CLIPBOARD_STORAGE_KEY)
  } catch { /* 当前窗口仍可继续使用内存剪贴板 */ }
}

export function sameObj(a: DbObjRef | null, b: DbObjRef | null): boolean {
  if (!a || !b) return false
  return a.connectionId === b.connectionId && a.schema === b.schema
    && a.objType === b.objType && a.name === b.name
}

interface DbClipboardState {
  /** 最近点击的目标库，独立于已选中和已复制的源对象。 */
  pasteTarget: { connectionId: string; schema: string } | null
  setPasteTarget: (target: { connectionId: string; schema: string }) => void
  /** 当前选中的对象（用于高亮 + Mod+C 复制目标），全局唯一 */
  selected: DbObjRef | null
  /** 已复制到内部剪贴板的对象（用于库内粘贴/迁移），与系统剪贴板的对象名同步设置 */
  clipboard: DbObjRef | null
  /** 多选复制时的全部表名（单选时长度为 1 = [clipboard.name]）；多表迁移用 */
  clipboardTables: string[]
  select:   (o: DbObjRef | null) => void
  copy:     (o: DbObjRef) => void
  /** 多选复制：primary 作为主对象（提供 conn/schema/objType 上下文），names 为全部表名 */
  copyMany: (primary: DbObjRef, names: string[]) => void
  clear:    () => void
}

const persisted = readPersistedClipboard()

export const useDbClipboard = create<DbClipboardState>((set) => ({
  pasteTarget: null,
  setPasteTarget: (pasteTarget) => set({ pasteTarget }),
  selected: null,
  clipboard: persisted?.clipboard ?? null,
  clipboardTables: persisted?.clipboardTables ?? [],
  select:   (selected) => set({ selected }),
  copy:     (clipboard) => {
    const clipboardTables = [clipboard.name]
    set({ clipboard, clipboardTables })
    persistClipboard(clipboard, clipboardTables)
  },
  copyMany: (primary, names) => {
    const clipboardTables = names.filter(Boolean)
    set({ clipboard: primary, clipboardTables })
    persistClipboard(primary, clipboardTables)
  },
  clear:    () => {
    set({ clipboard: null, clipboardTables: [] })
    persistClipboard(null)
  },
}))

/** 从共享存储同步其他 WebView 窗口刚复制的数据库对象。 */
export function syncDbClipboardFromStorage(): void {
  const next = readPersistedClipboard()
  useDbClipboard.setState({
    clipboard: next?.clipboard ?? null,
    clipboardTables: next?.clipboardTables ?? [],
  })
}

if (typeof window !== 'undefined') {
  window.addEventListener('storage', (event) => {
    if (event.key === DB_CLIPBOARD_STORAGE_KEY) syncDbClipboardFromStorage()
  })
}
