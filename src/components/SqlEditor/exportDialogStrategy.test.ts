import assert from 'node:assert/strict'
import test from 'node:test'
import { boundedRowBatches, boundedTextChunks, canReuseCachedResult, formatCachedText, formatCachedTextChunks } from './exportDialogStrategy.ts'
import { EXPORT_SIZE_SAMPLE } from './exportSizeFixture.testUtils.ts'

const result = {
  columns: ['id', 'display name'],
  rows: [["12", "O'Reilly"], [null, 'line\nbreak']],
}

test('cached SQL export preserves the existing unquoted identifiers and value encoding', () => {
  assert.equal(
    formatCachedText(result, 'sql', 'order items'),
    "INSERT INTO order items (id, display name) VALUES (12, 'O''Reilly');\n"
      + "INSERT INTO order items (id, display name) VALUES (NULL, 'line\nbreak');\n",
  )
})

test('cached CSV, TSV, JSON and JSONL exports preserve their current text', () => {
  assert.equal(
    formatCachedText(result, 'csv', 'unused'),
    'id,display name\n12,O\'Reilly\n,"line\nbreak"\n',
  )
  assert.equal(
    formatCachedText(result, 'tsv', 'unused'),
    'id\tdisplay name\n12\tO\'Reilly\n\t"line\nbreak"\n',
  )
  assert.equal(
    formatCachedText(result, 'json', 'unused'),
    '[\n  {\n    "id": "12",\n    "display name": "O\'Reilly"\n  },\n  {\n    "id": null,\n    "display name": "line\\nbreak"\n  }\n]',
  )
  assert.equal(
    formatCachedText(result, 'jsonl', 'unused'),
    '{"id":"12","display name":"O\'Reilly"}\n{"id":null,"display name":"line\\nbreak"}\n',
  )
})

test('cached Markdown export preserves its text and Parquet bypasses cached text serialization', () => {
  const expected = '| id | display name |\n| --- | ------------ |\n| 12 | O\'Reilly |\n| NULL | line break |\n'
  assert.equal(formatCachedText(result, 'md', 'unused'), expected)
  assert.equal(canReuseCachedResult('csv'), true)
  assert.equal(canReuseCachedResult('xlsx'), true)
  assert.equal(canReuseCachedResult('parquet'), false)
})

test('cached text chunks concatenate to the existing output for every supported text format', () => {
  const formats = ['csv', 'tsv', 'json', 'jsonl', 'sql', 'md'] as const
  const cases = [
    result,
    { columns: ['duplicate', 'duplicate', 'quoted'], rows: [['first', 'last', 'a\r\nb|c']] },
    { columns: ['id'], rows: [] },
  ]
  for (const format of formats) {
    for (const item of cases) {
      const chunks = Array.from(formatCachedTextChunks(item, format, 'table name'))
      assert.ok(chunks.every(chunk => chunk.length > 0))
      assert.equal(chunks.join(''), formatCachedText(item, format, 'table name'), `${format}`)
    }
  }
})

test('20,000 short rows preserve the fixed byte baseline for every text export format', () => {
  const expectedBytes = {
    csv: 428_899,
    tsv: 428_899,
    json: 1_168_892,
    jsonl: 808_890,
    sql: 1_348_890,
    md: 548_921,
  }
  for (const format of ['csv', 'tsv', 'json', 'jsonl', 'sql', 'md'] as const) {
    let bytes = 0
    for (const chunk of formatCachedTextChunks(EXPORT_SIZE_SAMPLE, format, 'orders')) {
      bytes += new TextEncoder().encode(chunk).byteLength
    }
    assert.equal(bytes, expectedBytes[format], `${format} byte baseline changed`)
  }
})

test('cached text keeps exact edge-case bytes and bounded chunks preserve Unicode code points', () => {
  const edge = { columns: ['duplicate', 'duplicate', 'quoted'], rows: [['first', 'last', 'a\r\nb|c']] }
  const expected = {
    csv: 'duplicate,duplicate,quoted\nfirst,last,"a\r\nb|c"\n',
    tsv: 'duplicate\tduplicate\tquoted\nfirst\tlast\t"a\r\nb|c"\n',
    json: '[\n  {\n    "duplicate": "last",\n    "quoted": "a\\r\\nb|c"\n  }\n]',
    jsonl: '{"duplicate":"last","quoted":"a\\r\\nb|c"}\n',
    sql: "INSERT INTO target (duplicate, duplicate, quoted) VALUES ('first', 'last', 'a\r\nb|c');\n",
    md: '| duplicate | duplicate | quoted |\n| --------- | --------- | ------ |\n| first | last | a b\\|c |\n',
  }
  for (const [format, text] of Object.entries(expected)) {
    assert.equal(formatCachedText(edge, format as keyof typeof expected, 'target'), text, format)
  }

  const chunks = Array.from(boundedTextChunks(['1234', '😀xyz'], 4))
  assert.deepEqual(chunks, ['1234', '😀xy', 'z'])
  assert.equal(chunks.join(''), '1234😀xyz')
  assert.ok(chunks.every(chunk => chunk.length <= 4))
  assert.deepEqual(Array.from(boundedTextChunks(['😀'], 1)), ['😀'])
})

test('cached CSV and TSV stream oversized cells in bounded pieces without changing bytes', () => {
  const value = `prefix,\"${'😀x'.repeat(160_000)}\r\nsuffix`
  const large = { columns: ['value'], rows: [[value]] }
  const expectedCell = `"${value.replace(/\"/g, '\"\"')}"`

  for (const format of ['csv', 'tsv'] as const) {
    const chunks = Array.from(formatCachedTextChunks(large, format, 'unused'))
    assert.equal(chunks.join(''), `value\n${expectedCell}\n`, format)
    assert.ok(chunks.every(chunk => chunk.length <= 64 * 1024), `${format} emitted an oversized fragment`)
  }
})

test('cached XLSX rows are grouped into bounded batches without changing row order or values', () => {
  const rows = [['one', 'a'], ['two', 'b'], ['three', 'c'], ['large', 'x'.repeat(100)]]
  const batches = Array.from(boundedRowBatches(rows, 120))
  assert.deepEqual(batches.flat(), rows)
  assert.equal(batches.length, 3)
  assert.ok(batches.every(batch => batch.length <= 1 || batch.reduce((n, row) => n + 32 + row.reduce((m, value) => m + value.length * 3 + 8, 0), 0) <= 120))
})
