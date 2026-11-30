import type { Text } from '@codemirror/state'

type FoldRange = { from: number; to: number }

// Gutter rows share one scan per immutable document. Weak keys do not retain
// old editor states after their normal undo/history lifetime ends.
const foldRanges = new WeakMap<Text, Map<number, FoldRange>>()

export function sqlParenFoldRange(text: Text, lineStart: number, _lineEnd: number): FoldRange | null {
  let cached = foldRanges.get(text)
  if (cached) return cached.get(lineStart) ?? null
  cached = new Map()
  foldRanges.set(text, cached)
  const doc = text.toString()
  const len = doc.length
  let quote: "'" | '"' | '`' | '[' | null = null
  let lineComment = false
  let blockComment = false
  const stack: number[] = []
  const ranges: Array<{ open: number; close: number }> = []

  for (let i = 0; i < len; i++) {
    const ch = doc[i]
    const next = doc[i + 1]
    if (lineComment) {
      if (ch === '\n') lineComment = false
      continue
    }
    if (blockComment) {
      if (ch === '*' && next === '/') { blockComment = false; i++ }
      continue
    }
    if (quote) {
      if (quote === '[') {
        if (ch === ']') quote = null
        continue
      }
      if (ch === quote) {
        if ((quote === '\'' || quote === '"') && next === quote) { i++; continue }
        quote = null
      }
      continue
    }
    if (ch === '-' && next === '-') { lineComment = true; i++; continue }
    if (ch === '/' && next === '*') { blockComment = true; i++; continue }
    if (ch === '\'') { quote = '\''; continue }
    if (ch === '"') { quote = '"'; continue }
    if (ch === '`') { quote = '`'; continue }
    if (ch === '[') { quote = '['; continue }
    if (ch === '(') stack.push(i)
    else if (ch === ')' && stack.length) ranges.push({ open: stack.pop()!, close: i })
  }

  for (const r of ranges) {
    const openLine = doc.lastIndexOf('\n', r.open) + 1
    const closeLine = doc.lastIndexOf('\n', r.close) + 1
    if (closeLine === openLine || cached.has(openLine)) continue
    const innerFrom = r.open + 1
    const innerTo = r.close
    if (innerTo <= innerFrom) continue
    cached.set(openLine, { from: innerFrom, to: innerTo })
  }
  return cached.get(lineStart) ?? null
}
