import assert from 'node:assert/strict'
import test from 'node:test'
import { collectSortedRowIndices, formatIndexedRowsInChunks, formatSelectedRowsTsv } from './resultClipboard.ts'

test('formats selected clipboard rows above 32 MiB without truncating data', () => {
  const payload = 'x'.repeat(16 * 1024 * 1024 + 1)
  const text = formatSelectedRowsTsv([[payload]])

  assert.equal(text.length, payload.length)
  assert.equal(text, payload)
})

test('formats indexed rows in bounded chunks and preserves separators', async () => {
  let yields = 0
  const text = await formatIndexedRowsInChunks(
    5,
    index => `row-${index}`,
    '\n',
    2,
    async () => { yields++ },
  )

  assert.equal(text, 'row-0\nrow-1\nrow-2\nrow-3\nrow-4')
  assert.equal(yields, 2)
})

test('collects valid selected row indices in order while yielding during large selections', async () => {
  let yields = 0
  const indices = await collectSortedRowIndices(
    ['8', '2', 'invalid', '-1', '5', '2', '100'],
    10,
    2,
    async () => { yields++ },
  )

  assert.deepEqual(indices, [2, 2, 5, 8])
  assert.ok(yields > 0)
})
