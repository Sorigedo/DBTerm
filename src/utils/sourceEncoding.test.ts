import test from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'

// UTF-8 中文误按 GBK 解码后常出现私用区字符及这些异常组合。
const corrupted = new RegExp('[\uE000-\uF8FF\uFFFD]|' + [
  '\u93c2\u677f', '\u9359\u62bd', '\u93cd\u56e9', '\u9428\u69d8',
].join('|'))

test('application text sources contain no known encoding corruption', () => {
  assert.ok(corrupted.test(String.fromCharCode(0xe123)))
  assert.ok(corrupted.test(String.fromCharCode(0xfffd)))
  assert.ok(corrupted.test('\u93c2\u677f'))
  assert.ok(!corrupted.test('新建查询、左右分屏、数据库连接'))
  const failures: string[] = []
  function scan(root: string) {
    for (const entry of readdirSync(root, { withFileTypes: true })) {
      const path = join(root, entry.name)
      if (entry.isDirectory()) { scan(path); continue }
      if (!/\.(?:tsx?|rs|css|html|json)$/.test(path)) continue
      const text = readFileSync(path, 'utf8')
      text.split(/\r?\n/).forEach((line, i) => {
        if (corrupted.test(line)) failures.push(path + ':' + (i + 1))
      })
    }
  }
  scan('src')
  scan('src-tauri/src')
  assert.deepEqual(failures, [])
})
