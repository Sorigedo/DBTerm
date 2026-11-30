import test from 'node:test'
import assert from 'node:assert/strict'
import { Text } from '@codemirror/state'
import { sqlParenFoldRange } from './sqlParenFold.ts'

test('fold gutter scans each immutable document once across visible lines', () => {
  const doc = Text.of(Array.from({ length: 10000 }, (_, i) => 'SELECT (value_' + i + ');'))
  let serializations = 0
  const original = doc.toString.bind(doc)
  Object.defineProperty(doc, 'toString', { value: () => { serializations++; return original() } })
  for (let line = 1; line <= 80; line++) {
    const { from, to } = doc.line(line)
    assert.equal(sqlParenFoldRange(doc, from, to), null)
  }
  assert.equal(serializations, 1)
  const updated = doc.replace(0, doc.line(1).to, Text.of(['SELECT (', '1', ');']))
  const line = updated.line(1)
  assert.deepEqual(sqlParenFoldRange(updated, line.from, line.to), { from: 8, to: 11 })
  assert.equal(sqlParenFoldRange(doc, 0, doc.line(1).to), null)
})

test('cached fold ranges equal the previous implementation for every line', () => {
  const inputs = [
    'SELECT 1;',
    'SELECT (\n a, (\n b\n )\n);',
    '/* ( ) */ SELECT (\n -- )\n 1\n);',
    'SELECT (1), (\n2\n);\nSELECT (\n3\n);',
    'SELECT (\n unclosed',
    'SELECT (\n 中文😀\n);',
    "SELECT '(ignored)', \"(ignored)\", [z(a)] FROM (\n SELECT 1\n);",
    "SELECT 'a''(b)', (\n1\n);",
  ]
  for (const input of inputs) {
    const doc = Text.of(input.split('\n'))
    for (let i = 1; i <= doc.lines; i++) {
      const { from, to } = doc.line(i)
      assert.deepEqual(sqlParenFoldRange(doc, from, to), previousFoldRange(input, from, to))
    }
  }
})

function previousFoldRange(doc: string, lineStart: number, lineEnd: number): { from: number; to: number } | null {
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
    if (openLine !== lineStart || closeLine === openLine) continue
    const innerFrom = r.open + 1
    const innerTo = r.close
    if (innerTo <= innerFrom) continue
    return { from: innerFrom, to: innerTo }
  }
  if (lineEnd - lineStart > 0) return null
  return null
}


test('weak fold cache does not keep obsolete CodeMirror documents alive', { skip: typeof globalThis.gc !== 'function' }, async () => {
  let doc: Text | null = Text.of(['SELECT (', '1', ');'])
  sqlParenFoldRange(doc, 0, 8)
  const reference = new WeakRef(doc)
  doc = null
  for (let i = 0; i < 10; i++) {
    await new Promise(resolve => setTimeout(resolve, 0))
    globalThis.gc?.()
  }
  assert.equal(reference.deref(), undefined)
})
