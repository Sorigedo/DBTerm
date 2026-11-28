import { create } from 'zustand'
import { persist, type StateStorage } from 'zustand/middleware'
import { createDebouncedJSONStorage } from './queryStorePersistence.ts'

const historyBrowserStorage: StateStorage = {
  getItem: (name) => {
    if (typeof window === 'undefined') return null
    try { return window.localStorage.getItem(name) } catch { return null }
  },
  setItem: (name, value) => {
    if (typeof window === 'undefined') return
    window.localStorage.setItem(name, value)
  },
  removeItem: (name) => {
    if (typeof window === 'undefined') return
    try { window.localStorage.removeItem(name) } catch { /* ignore unavailable storage */ }
  },
}

const historyStorage = createDebouncedJSONStorage<{ entries: QueryHistoryEntry[] }>(historyBrowserStorage)

export function flushQueryHistoryPersistence(): void {
  historyStorage.flush()
}

export interface QueryHistoryEntry {
  id: string
  connId: string
  sql: string
  success: boolean
  at: number            // 执行时间戳
  pinned: boolean       // 收藏：置顶且不过期
  executionTimeMs?: number
  rowsAffected?: number
  error?: string
}

export const QUERY_HISTORY_LIMITS = {
  maxEntries: 500,
  maxSqlChars: 100_000,
  maxTotalSqlChars: 1_000_000,
  maxPinnedEntries: 100,
  maxPinnedSqlChars: 200_000,
} as const

const { maxEntries: MAX_ENTRIES, maxSqlChars: MAX_SQL_CHARS, maxTotalSqlChars: MAX_TOTAL_SQL_CHARS } = QUERY_HISTORY_LIMITS
const EXPIRE_MS = 30 * 24 * 60 * 60 * 1000 // 未收藏的 30 天过期

interface AddQueryOpts {
  executionTimeMs?: number
  rowsAffected?: number
  error?: string
}

interface QueryHistoryState {
  entries: QueryHistoryEntry[]
  addQuery: (connId: string, sql: string, success: boolean, opts?: AddQueryOpts) => void
  togglePin: (id: string) => boolean
  remove: (id: string) => void
  clear: (connId: string) => void
}

function prune(entries: QueryHistoryEntry[]): QueryHistoryEntry[] {
  const now = Date.now()
  let count = 0
  let pinnedCount = 0
  let restSorted = true
  let previousAt = Infinity
  for (const entry of entries) {
    if ((!entry.pinned && now - entry.at >= EXPIRE_MS) || entry.sql.length > MAX_SQL_CHARS) continue
    count++
    if (entry.pinned) pinnedCount++
    else {
      if (entry.at > previousAt) restSorted = false
      previousAt = entry.at
    }
  }
  const output: QueryHistoryEntry[] = []
  let total = 0
  const append = (entry: QueryHistoryEntry) => {
    total += entry.sql.length
    if (entry.pinned || total <= MAX_TOTAL_SQL_CHARS) output.push(entry)
  }
  // The normal path allocates only the final snapshot. No filter/map/sort
  // scratch arrays for every statement in a 5k/10k batch.
  if (count <= MAX_ENTRIES) {
    for (const entry of entries) {
      if ((entry.pinned || now - entry.at < EXPIRE_MS) && entry.sql.length <= MAX_SQL_CHARS) append(entry)
    }
    return output
  }
  for (const entry of entries) {
    if (entry.pinned && entry.sql.length <= MAX_SQL_CHARS) append(entry)
  }
  let remaining = Math.max(0, MAX_ENTRIES - pinnedCount)
  const unpinned = restSorted ? entries : entries.filter(entry => !entry.pinned).sort((a, b) => b.at - a.at)
  for (const entry of unpinned) {
    if (remaining === 0) break
    if (entry.pinned || now - entry.at >= EXPIRE_MS || entry.sql.length > MAX_SQL_CHARS) continue
    remaining--
    append(entry)
  }
  return output
}

export const useQueryHistoryStore = create<QueryHistoryState>()(
  persist(
    (set) => ({
      entries: [],
      addQuery: (connId, sql, success, opts) => set((s) => {
        const trimmed = sql.trim()
        if (!trimmed) return s
        // 超长脚本仍正常执行，但不写入 localStorage 历史，避免触发 QuotaExceededError。
        if (trimmed.length > MAX_SQL_CHARS) return s
        const duplicateIndex = s.entries.findIndex(e => e.connId === connId && e.sql === trimmed)
        const dup = s.entries[duplicateIndex]
        const entry: QueryHistoryEntry = {
          id: dup?.id ?? `q-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
          connId,
          sql: trimmed,
          success,
          at: Date.now(),
          pinned: dup?.pinned ?? false,
          executionTimeMs: opts?.executionTimeMs,
          rowsAffected: opts?.rowsAffected,
          error: opts?.error,
        }
        const next = [entry, ...s.entries]
        if (duplicateIndex >= 0) next.splice(duplicateIndex + 1, 1)
        return { entries: prune(next) }
      }),
      togglePin: (id) => {
        let changed = false
        set((s) => {
          const entry = s.entries.find(e => e.id === id)
          if (!entry) return s
          if (entry.pinned) {
            changed = true
            return { entries: s.entries.map(e => e.id === id ? { ...e, pinned: false } : e) }
          }
          const pinned = s.entries.filter(e => e.pinned)
          const pinnedChars = pinned.reduce((total, e) => total + e.sql.length, 0)
          if (pinned.length >= QUERY_HISTORY_LIMITS.maxPinnedEntries || pinnedChars + entry.sql.length > QUERY_HISTORY_LIMITS.maxPinnedSqlChars) return s
          changed = true
          return { entries: s.entries.map(e => e.id === id ? { ...e, pinned: true } : e) }
        })
        return changed
      },
      remove: (id) => set((s) => ({ entries: s.entries.filter(e => e.id !== id) })),
      clear: (connId) => set((s) => ({
        entries: s.entries.filter(e => e.connId !== connId || e.pinned),
      })),
    }),
    { name: 'dbterm-query-history', storage: historyStorage }
  )
)
