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
  let currentLine = 0
  const stack: Array<{ open: number; line: number }> = []

  for (let i = 0; i < len; i++) {
    const ch = doc[i]
    if (ch === '\n') currentLine = i + 1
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
    if (ch === '(') stack.push({ open: i, line: currentLine })
    else if (ch === ')' && stack.length) {
      const { open, line } = stack.pop()!
      if (line !== currentLine && !cached.has(line)) {
        cached.set(line, { from: open + 1, to: i })
      }
    }
  }
  return cached.get(lineStart) ?? null
}
