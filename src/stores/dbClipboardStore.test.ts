import assert from 'node:assert/strict'
import test from 'node:test'
import type { DbObjRef } from './dbClipboardStore.ts'
import { deserializeDbClipboard, serializeDbClipboard } from './dbClipboardStore.ts'

const table: DbObjRef = {
  connectionId: 'source-1',
  connType: 'mysql',
  schema: 'analytics',
  objType: 'table',
  name: 'orders',
}

test('数据库对象剪贴板可在窗口之间恢复源对象和多选表名', () => {
  const raw = serializeDbClipboard(table, ['orders', 'order_items'])

  assert.deepEqual(deserializeDbClipboard(raw), {
    clipboard: table,
    clipboardTables: ['orders', 'order_items'],
  })
})

test('数据库对象剪贴板拒绝损坏或非表对象载荷', () => {
  assert.equal(deserializeDbClipboard('{bad json'), null)
  assert.equal(deserializeDbClipboard(JSON.stringify({ clipboard: { name: 'orders' } })), null)
})
