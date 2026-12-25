import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'

test('SQL editor does not recompute selection matches on every selection change', () => {
  const source = readFileSync(new URL('./index.tsx', import.meta.url), 'utf8')
  const setup = source.match(/const editorBasicSetup = useMemo\(\(\) => \(\{([\s\S]*?)\}\), \[\]\)/)?.[1] ?? ''

  assert.match(setup, /highlightSelectionMatches:\s*false/)
  assert.doesNotMatch(setup, /highlightSelectionMatches:\s*true/)
})

test('SQL editor skips table hover hit-testing while dragging a text selection', () => {
  const source = readFileSync(new URL('./index.tsx', import.meta.url), 'utf8')
  const mousemove = source.match(/mousemove\(e, view\) \{([\s\S]*?)\n    \},/)?.[1] ?? ''
  const dragGuard = mousemove.indexOf('if (e.buttons !== 0) return false')
  const hitTest = mousemove.indexOf('view.posAtCoords')

  assert.notEqual(dragGuard, -1)
  assert.notEqual(hitTest, -1)
  assert.ok(dragGuard < hitTest)
})

test('object editor uses the same single-selection path as the SQL editor', () => {
  const source = readFileSync(new URL('./ObjectEditor.tsx', import.meta.url), 'utf8')
  const setup = source.match(/basicSetup=\{\{([\s\S]*?)\}\}/)?.[1] ?? ''

  assert.match(setup, /allowMultipleSelections:\s*false/)
  assert.match(setup, /dropCursor:\s*false/)
  assert.match(setup, /rectangularSelection:\s*false/)
  assert.match(setup, /crosshairCursor:\s*false/)
  assert.match(setup, /highlightSelectionMatches:\s*false/)
  assert.doesNotMatch(setup, /drawSelection:\s*false/)
})

test('SQL editor does not force persistence when focus leaves the editor', () => {
  const source = readFileSync(new URL('./index.tsx', import.meta.url), 'utf8')
  const editor = source.match(/<div className="sql-editor-wrap"([\s\S]*?)>\n          <CodeMirror/)?.[1] ?? ''

  assert.doesNotMatch(editor, /onBlurCapture/)
})
