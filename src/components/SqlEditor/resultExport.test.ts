import assert from 'node:assert/strict'
import test from 'node:test'
import { formatResultTextChunks } from './resultExport.ts'
import { boundedRowBatches } from './exportDialogStrategy.ts'

test('formats streamed result text exactly like the existing result export', () => {
  const columns = ['id', 'display name']
  const rows = [['12', "O'Reilly"], [null, 'line\nbreak']] as (string | null)[][]
  const expected: Record<string, string> = {
    csv: 'id,display name\n12,O\'Reilly\n,"line\nbreak"\n',
    json: '[\n  {\n    "id": "12",\n    "display name": "O\'Reilly"\n  },\n  {\n    "id": null,\n    "display name": "line\\nbreak"\n  }\n]',
    sql: '-- 共 2 行，请将 your_table 替换为实际表名\nINSERT INTO your_table (id, display name) VALUES (12, \'O\'\'Reilly\');\nINSERT INTO your_table (id, display name) VALUES (NULL, \'line\nbreak\');\n',
    md: '| id | display name |\n| --- | ------------ |\n| 12 | O\'Reilly |\n| NULL | line\nbreak |\n',
  }

  for (const [format, text] of Object.entries(expected)) {
    const chunks = Array.from(formatResultTextChunks(columns, rows, format as keyof typeof expected, 2, row =>
      `INSERT INTO your_table (${columns.join(', ')}) VALUES (${row.map(value => value === null ? 'NULL' : /^-?\d+(\.\d+)?$/.test(value) ? value : `'${value.replace(/'/g, "''")}'`).join(', ')});`,
    ))
    assert.equal(chunks.join(''), text, format)
  }
})

test('streams oversized CSV result cells in bounded pieces without changing bytes', () => {
  const value = `prefix,\"${'😀x'.repeat(160_000)}\r\nsuffix`
  const columns = ['value']
  const chunks = Array.from(formatResultTextChunks(columns, [[value]], 'csv', 1, () => ''))
  assert.equal(chunks.join(''), `value\n"${value.replace(/\"/g, '\"\"')}"\n`)
  assert.ok(chunks.every(chunk => chunk.length <= 64 * 1024))
})
