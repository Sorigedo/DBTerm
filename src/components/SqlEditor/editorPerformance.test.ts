import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'

test('SQL editor does not recompute selection matches on every selection change', () => {
  const source = readFileSync(new URL('./index.tsx', import.meta.url), 'utf8')
  const setup = source.match(/const editorBasicSetup = useMemo\(\(\) => \(\{([\s\S]*?)\}\), \[\]\)/)?.[1] ?? ''

  assert.match(setup, /highlightSelectionMatches:\s*false/)
  assert.doesNotMatch(setup, /highlightSelectionMatches:\s*true/)
})
