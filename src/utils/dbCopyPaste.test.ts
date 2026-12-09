import assert from 'node:assert/strict'
import test from 'node:test'
import { makeTableMigratePreset } from './dbCopyPastePlan.ts'

test('跨库粘贴为迁移页面保留源表、目标库和多选表名', () => {
  assert.deepEqual(makeTableMigratePreset(
    { connectionId: 'source', schema: 'app' },
    { connectionId: 'target', schema: 'archive' },
    ['orders', 'order_items'],
  ), {
    srcId: 'source',
    srcSchema: 'app',
    srcTable: 'orders',
    srcTables: ['orders', 'order_items'],
    dstId: 'target',
    dstSchema: 'archive',
  })
})
