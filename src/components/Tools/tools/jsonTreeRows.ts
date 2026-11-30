export type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue }

export type JsonTreeRow =
  | { kind: 'branch'; key: string; path: string; name?: string; value: JsonValue; depth: number; collapsed: boolean; count: number }
  | { kind: 'primitive'; key: string; name?: string; value: JsonValue; depth: number }
  | { kind: 'close'; key: string; value: JsonValue; depth: number }

export function flattenJsonRows(value: JsonValue, collapsed: Set<string>, path = '$', depth = 0, name?: string): JsonTreeRow[] {
  const rows: JsonTreeRow[] = []
  const append = (value: JsonValue, path: string, depth: number, name?: string) => {
    if (!value || typeof value !== 'object') {
      rows.push({ kind: 'primitive', key: path, name, value, depth })
      return
    }
    const children = Object.entries(value as Record<string, JsonValue>)
    const isCollapsed = collapsed.has(path)
    rows.push({ kind: 'branch', key: path, path, name, value, depth, collapsed: isCollapsed, count: children.length })
    if (isCollapsed) return
    for (const [key, child] of children) append(child, `${path}.${key}`, depth + 1, key)
    rows.push({ kind: 'close', key: `${path}.__close`, value, depth })
  }
  append(value, path, depth, name)
  return rows
}
